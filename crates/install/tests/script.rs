//! The spliced script from the game's own archives, which stay out of git. Run with
//! `MARIE_DATA_DIR=<dir with data1.dat..data4.dat> cargo test -p install --release --test script -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Instant;

use format::exec::Exec;
use install::{EXEC, game};

#[test]
#[ignore = "needs the game's archives in MARIE_DATA_DIR"]
fn the_vita_and_the_desktop_play_the_same_spliced_script() {
    let data = PathBuf::from(std::env::var_os("MARIE_DATA_DIR").expect("set MARIE_DATA_DIR"));
    let archives = install::mount(&data, &data.join("data4.dat")).unwrap();
    let read = |vfs: &dyn res::Source, entry: format::libp::Entry| {
        vfs.read(entry, 0, usize::try_from(entry.read_len()).unwrap())
            .unwrap()
    };
    let entry = archives.lookup(EXEC).unwrap();
    let clock = Instant::now();
    let fabula = Exec::parse(&read(&archives, entry)).unwrap();
    let alone = clock.elapsed();
    let clock = Instant::now();
    let spliced = install::script(&archives).unwrap();
    println!("data4 alone {alone:?}, spliced {:?}", clock.elapsed());

    assert!(spliced.data.starts_with(&fabula.data));
    assert!(spliced.messages.starts_with(&fabula.messages));
    assert!(spliced.labels.starts_with(&fabula.labels));
    assert!(spliced.variables.starts_with(&fabula.variables));
    let edited = fabula.code.iter().zip(&spliced.code);
    let edited = edited.filter(|(old, new)| old != new).count();
    assert!(edited <= 8 * 11, "{edited} bytes edited in place");

    let folder =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-scratch/install-script");
    let _ = std::fs::remove_dir_all(&folder);
    let layout =
        game::Layout::of([(EXEC, entry)], vec![(EXEC, spliced.to_bytes().unwrap())]).unwrap();
    assert!(layout.write(&archives, &folder, |_| {}).unwrap());
    let vita = game::mount(&folder).unwrap();
    // Not `assert_eq!`, which would print the game's text.
    let same = install::script(&vita).unwrap() == spliced;
    assert!(same, "game.dat holds another script");
    std::fs::remove_dir_all(&folder).unwrap();
}
