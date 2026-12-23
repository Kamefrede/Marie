// An ALSA output that plays nothing and keeps real time. ALSA's `type null` takes samples as fast as they come, so
// DirectSound's play cursor under Wine ran about 3.7 times the wall clock. This device consumes frames at the
// stream's own rate by CLOCK_MONOTONIC, never ahead of what was written.
#include <alsa/asoundlib.h>
#include <alsa/pcm_external.h>
#include <stdint.h>
#include <sys/timerfd.h>
#include <time.h>
#include <unistd.h>

struct clock_pcm {
  snd_pcm_ioplug_t io;
  int timer;
  int running;
  uint64_t written;
  uint64_t played;
  uint64_t last_ns;
  uint64_t rest; // frames * 1e9 not yet whole
  // ioplug reads a pointer inside the buffer as progress modulo the buffer, so a whole buffer drained between two
  // reads (a late writer) looked like none and froze the stream. With SND_PCM_IOPLUG_FLAG_BOUNDARY_WA the pointer runs
  // to the boundary instead.
  snd_pcm_uframes_t boundary;
};

static uint64_t now_ns(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static void advance(struct clock_pcm *c) {
  uint64_t now = now_ns();
  if (c->running) {
    uint64_t scaled = (now - c->last_ns) * c->io.rate + c->rest;
    c->played += scaled / 1000000000u;
    c->rest = scaled % 1000000000u;
    if (c->played >= c->written) {
      c->played = c->written;
      c->rest = 0;
    }
  }
  c->last_ns = now;
}

static void arm(struct clock_pcm *c, int on) {
  struct itimerspec spec = {0};
  if (on) {
    uint64_t ns = (uint64_t)c->io.period_size * 1000000000u / c->io.rate;
    spec.it_interval.tv_sec = spec.it_value.tv_sec = ns / 1000000000u;
    spec.it_interval.tv_nsec = spec.it_value.tv_nsec = ns % 1000000000u;
  }
  timerfd_settime(c->timer, 0, &spec, NULL);
}

static int clock_start(snd_pcm_ioplug_t *io) {
  struct clock_pcm *c = io->private_data;
  c->last_ns = now_ns();
  c->running = 1;
  arm(c, 1);
  return 0;
}

static int clock_stop(snd_pcm_ioplug_t *io) {
  struct clock_pcm *c = io->private_data;
  advance(c);
  c->running = 0;
  arm(c, 0);
  return 0;
}

static snd_pcm_sframes_t clock_pointer(snd_pcm_ioplug_t *io) {
  struct clock_pcm *c = io->private_data;
  advance(c);
  return (snd_pcm_sframes_t)(c->played % c->boundary);
}

static snd_pcm_sframes_t clock_transfer(snd_pcm_ioplug_t *io, const snd_pcm_channel_area_t *areas,
                                        snd_pcm_uframes_t offset, snd_pcm_uframes_t size) {
  struct clock_pcm *c = io->private_data;
  (void)areas;
  (void)offset;
  advance(c);
  c->written += size;
  return (snd_pcm_sframes_t)size;
}

static int clock_prepare(snd_pcm_ioplug_t *io) {
  struct clock_pcm *c = io->private_data;
  snd_pcm_sw_params_t *sw;
  int err;
  snd_pcm_sw_params_alloca(&sw);
  if ((err = snd_pcm_sw_params_current(io->pcm, sw)) < 0) return err;
  if ((err = snd_pcm_sw_params_get_boundary(sw, &c->boundary)) < 0) return err;
  c->written = c->played = c->rest = 0;
  c->running = 0;
  arm(c, 0);
  return 0;
}

static int clock_poll_revents(snd_pcm_ioplug_t *io, struct pollfd *pfd, unsigned int nfds, unsigned short *revents) {
  struct clock_pcm *c = io->private_data;
  uint64_t expirations;
  (void)pfd;
  (void)nfds;
  if (read(c->timer, &expirations, sizeof expirations) < 0) {
    // Nothing expired yet: the caller polled early.
  }
  *revents = POLLOUT;
  return 0;
}

static int clock_close(snd_pcm_ioplug_t *io) {
  struct clock_pcm *c = io->private_data;
  close(c->timer);
  free(c);
  return 0;
}

static const snd_pcm_ioplug_callback_t callbacks = {
    .start = clock_start,
    .stop = clock_stop,
    .pointer = clock_pointer,
    .transfer = clock_transfer,
    .prepare = clock_prepare,
    .poll_revents = clock_poll_revents,
    .close = clock_close,
};

static int constrain(snd_pcm_ioplug_t *io) {
  static const unsigned int access[] = {SND_PCM_ACCESS_RW_INTERLEAVED, SND_PCM_ACCESS_RW_NONINTERLEAVED};
  static const unsigned int formats[] = {SND_PCM_FORMAT_U8,     SND_PCM_FORMAT_S16_LE,   SND_PCM_FORMAT_S24_LE,
                                         SND_PCM_FORMAT_S32_LE, SND_PCM_FORMAT_FLOAT_LE, SND_PCM_FORMAT_S24_3LE};
  int err;
  if ((err = snd_pcm_ioplug_set_param_list(io, SND_PCM_IOPLUG_HW_ACCESS, 2, access)) < 0) return err;
  if ((err = snd_pcm_ioplug_set_param_list(io, SND_PCM_IOPLUG_HW_FORMAT, 6, formats)) < 0) return err;
  if ((err = snd_pcm_ioplug_set_param_minmax(io, SND_PCM_IOPLUG_HW_CHANNELS, 1, 8)) < 0) return err;
  if ((err = snd_pcm_ioplug_set_param_minmax(io, SND_PCM_IOPLUG_HW_RATE, 8000, 192000)) < 0) return err;
  if ((err = snd_pcm_ioplug_set_param_minmax(io, SND_PCM_IOPLUG_HW_PERIODS, 2, 1024)) < 0) return err;
  return snd_pcm_ioplug_set_param_minmax(io, SND_PCM_IOPLUG_HW_BUFFER_BYTES, 64, 4 * 1024 * 1024);
}

SND_PCM_PLUGIN_DEFINE_FUNC(marie_clock) {
  struct clock_pcm *c;
  int err;
  (void)root;
  (void)conf;
  if (stream != SND_PCM_STREAM_PLAYBACK) return -EINVAL;
  c = calloc(1, sizeof *c);
  if (!c) return -ENOMEM;
  c->timer = timerfd_create(CLOCK_MONOTONIC, TFD_NONBLOCK | TFD_CLOEXEC);
  if (c->timer < 0) {
    free(c);
    return -errno;
  }
  c->io.version = SND_PCM_IOPLUG_VERSION;
  c->io.name = "marie clock";
  c->io.callback = &callbacks;
  c->io.private_data = c;
  c->io.poll_fd = c->timer;
  c->io.poll_events = POLLIN;
  c->io.flags = SND_PCM_IOPLUG_FLAG_MONOTONIC | SND_PCM_IOPLUG_FLAG_BOUNDARY_WA;
  if ((err = snd_pcm_ioplug_create(&c->io, name, stream, mode)) < 0) {
    close(c->timer);
    free(c);
    return err;
  }
  if ((err = constrain(&c->io)) < 0) {
    snd_pcm_ioplug_delete(&c->io);
    return err;
  }
  *pcmp = c->io.pcm;
  return 0;
}

SND_PCM_PLUGIN_SYMBOL(marie_clock);
