//! What a release's converter carries inside itself: `build.rs` says where each comes from. A developer's build has none.

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
