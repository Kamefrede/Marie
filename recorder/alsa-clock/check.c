// Checks alsa-clock on the default device ALSA_CONFIG_PATH names: a writer that starves past a whole buffer still
// finds room afterwards, and one second of frames takes one second within 1 %.
#include <alsa/asoundlib.h>
#include <time.h>
#include <unistd.h>

static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

int main(void) {
  static short frames[44100 * 2];
  snd_pcm_t *pcm;
  snd_pcm_uframes_t buffer, period;
  if (snd_pcm_open(&pcm, "default", SND_PCM_STREAM_PLAYBACK, SND_PCM_NONBLOCK) < 0) return 2;
  if (snd_pcm_set_params(pcm, SND_PCM_FORMAT_S16_LE, SND_PCM_ACCESS_RW_INTERLEAVED, 2, 44100, 0, 100000) < 0) return 2;
  snd_pcm_get_params(pcm, &buffer, &period);
  snd_pcm_writei(pcm, frames, buffer);
  usleep(300000);
  snd_pcm_sframes_t room = snd_pcm_avail_update(pcm);
  if (room < (snd_pcm_sframes_t)buffer) {
    printf("FAIL: alsa-clock: %ld of %lu frames free after a starve longer than the buffer\n", (long)room, buffer);
    return 1;
  }
  snd_pcm_writei(pcm, frames, buffer);
  double start = now();
  long taken = 0;
  while (now() - start < 1.0) {
    room = snd_pcm_avail_update(pcm);
    if (room < 0) {
      printf("FAIL: alsa-clock: avail %ld\n", (long)room);
      return 1;
    }
    if (room > 0) taken += snd_pcm_writei(pcm, frames, room);
    usleep(5000);
  }
  if (taken < 43659 || taken > 44541) {
    printf("FAIL: alsa-clock took %ld frames in 1 s, not 44100 within 1 %%\n", taken);
    return 1;
  }
  printf("alsa-clock: room after a starve, %ld frames in 1 s\n", taken);
  return 0;
}
