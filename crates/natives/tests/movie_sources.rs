use format::exec::{Exec, Function};

const MOVIE_ID: u8 = 0x42;

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[test]
fn lists_each_named_movie_once_and_skips_a_short_pstr_inside_a_wide_one() {
    let mut data = utf16z("not a movie");
    let wide = u8::try_from(data.len()).expect("small data");
    data.extend(utf16z("mv_b"));
    data.resize(0x0009_0000, 0);
    let wide_far = data.len();
    data.extend(utf16z("mv_a"));
    let call = [0x2D, MOVIE_ID, 0, 0, 0];
    let mut code = Vec::new();
    // push0; pstr8 0x16 "mv_b"; callid MALIE_MOVIE
    code.extend([0x0F, 0x09, wide]);
    code.extend(call);
    // push0; pstr32 0x0009_0000 "mv_a": its operand ends in `09 00`, a one-byte pstr of offset 0 read alone.
    code.extend([0x0F, 0x0C]);
    code.extend(u32::try_from(wide_far).expect("small data").to_le_bytes());
    code.extend(call);
    // A second call of the same movie, with a 16-bit pstr.
    code.extend([0x0F, 0x0A, wide, 0]);
    code.extend(call);
    let exec = Exec {
        variables: Vec::new(),
        memory_size: 0,
        functions: vec![Function {
            name: "MALIE_MOVIE".to_owned(),
            id: u32::from(MOVIE_ID),
            offset: 0x10,
        }],
        labels: Vec::new(),
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    };
    assert_eq!(
        natives::movie_sources(&exec),
        Ok(vec!["mv_a".to_owned(), "mv_b".to_owned()])
    );
}

#[test]
fn a_call_without_a_string_constant_is_an_error() {
    let exec = Exec {
        variables: Vec::new(),
        memory_size: 0,
        functions: vec![Function {
            name: "MALIE_MOVIE".to_owned(),
            id: u32::from(MOVIE_ID),
            offset: 0x10,
        }],
        labels: Vec::new(),
        data: utf16z("mv_a"),
        code: vec![0x0F, 0x06, 0x2D, MOVIE_ID, 0, 0, 0],
        message_index: Vec::new(),
        messages: Vec::new(),
    };
    assert_eq!(
        natives::movie_sources(&exec),
        Err("MALIE_MOVIE call at code offset 0x2 has no string constant before it".to_owned())
    );
}
