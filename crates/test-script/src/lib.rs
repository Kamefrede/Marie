//! Scripts for tests, in the shape the real `exec.dat` has.
//!
//! - `main` calls the function `maliescenario`, and the story's labels stand inside it, so the story runs one call deep.
//! - A page is one message: `_ms_message`, then `_ms_out` and `_ms_pause` for each segment but the last, `_ms_out`,
//!   `_ms_page` and `_ms_clear`. Each is a function, so a page waits two calls deep, under a label that is not the story's.
//! - A timed wait, a film, a label's name and nearly every other message go through a function of their own too.
//! - A choice, a voice and the title point are sent from the story itself. The branch on a pick stands among the
//!   compiler's `$L` labels, and so does all the story after it up to its next label.
//!
//! [`Script`] panics on a page out of that order. The counts are in `research/script-shape.md`.

use format::exec::{Exec, Function, Label, Variable};

/// The story label a [`Script`] opens with.
pub const STORY: &str = "story";

const TAG: u8 = 0;
const SEND_MESSAGE: u8 = 1;
const GET_RESULT: u8 = 2;
const OPEN_DIALOG: u8 = 3;
const NATIVES: [(&str, u8); 4] = [
    ("tag", TAG),
    ("FrameLayer_SendMessage", SEND_MESSAGE),
    ("System_GetResult", GET_RESULT),
    ("MalieSystem_OpenDialog", OPEN_DIALOG),
];

const JUMP: u8 = 0x00;
const JUMP_IF_SET: u8 = 0x01;
const JUMP_IF_CLEAR: u8 = 0x02;
const CALL_NATIVE: u8 = 0x04;
const END: u8 = 0x05;
const LOAD: u8 = 0x06;
const STORE: u8 = 0x07;
const PUSH: u8 = 0x0D;
const POP: u8 = 0x0E;
const ADD: u8 = 0x14;
const EQUAL: u8 = 0x25;
const CALL: u8 = 0x2D;
const ARGUMENT: u8 = 0x2E;
const ENTER: u8 = 0x31;
const LEAVE: u8 = 0x33;

/// Variable memory below this is the test's own; the script keeps its window handle and its last pick above.
const OWN_MEMORY: u32 = 0x100;
const WINDOW: u32 = OWN_MEMORY;
const PICKED: u32 = OWN_MEMORY + 4;
const MEMORY_SIZE: u32 = OWN_MEMORY + 8;

/// The choice message that marks an option the player can pick.
const ENABLED: u32 = 0x1_0000;

/// What a script function sends as its message's two words.
#[derive(Clone, Copy)]
enum Words {
    None,
    First,
    Second,
    Both,
}

/// The script's functions that send one message each, by message number.
const SENDERS: [(u32, &str, Words); 21] = [
    (104, "MALIE_TEXTSPEED", Words::Both),
    (105, "MALIE_FONTSIZE", Words::First),
    (106, "MALIE_WAIT", Words::First),
    (140, "MALIE_SOUND", Words::Both),
    (141, "MALIE_SOUNDSTOP", Words::Second),
    (172, "MALIE_NAME", Words::Second),
    (173, "MALIE_FONTPOSITION", Words::First),
    (182, "MALIE_SESTOP", Words::First),
    (143, "MALIE_SE", Words::First),
    (190, "MALIE_CGFILTER", Words::Second),
    (191, "MALIE_CHARFILTER", Words::Second),
    (220, "_ms_page", Words::None),
    (221, "_ms_pause", Words::None),
    (222, "_ms_clear", Words::None),
    (223, "_ms_out", Words::None),
    (224, "_ms_message", Words::Second),
    (230, "MALIE_TAG_BEGIN", Words::First),
    (231, "MALIE_TAG_PARAM", Words::Both),
    (232, "MALIE_TAG_END", Words::None),
    (250, "MALIE_LABLE", Words::Second),
    (1000, "MALIE_END", Words::None),
];
/// `MALIE_MOVIE` takes both words, the film's name last.
const MOVIE: (u32, &str, Words) = (240, "MALIE_MOVIE", Words::Both);
/// The messages the real script sends from where it stands: the choice's three, the voice and the title point. A
/// character's move, 158 to 162, comes from inside `MALIE_CHARMOVE`; none of the five waits.
const SENT_DIRECTLY: [u32; 10] = [115, 116, 117, 142, 157, 158, 159, 160, 161, 162];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Clear,
    /// A message joined the page and its next segment is not shown yet.
    Joined,
    /// `_ms_out` showed a segment, which no wait has held yet.
    Out,
    /// `_ms_page` held the last segment.
    Turned,
}

/// A place to jump to that the code has not reached yet.
#[must_use]
#[derive(Clone, Copy)]
pub struct Ahead(usize);

pub struct Script {
    code: Vec<u8>,
    data: Vec<u8>,
    functions: Vec<Function>,
    labels: Vec<Label>,
    variables: Vec<Variable>,
    messages: Vec<u8>,
    message_index: Vec<std::ops::Range<u32>>,
    page: Page,
    compiled: usize,
}

impl Default for Script {
    fn default() -> Self {
        Self::new()
    }
}

fn offset(length: usize) -> u32 {
    u32::try_from(length).expect("a test script passes 4 GiB")
}

impl Script {
    /// A script that starts its story at once, under [`STORY`].
    #[must_use]
    pub fn new() -> Self {
        let mut script = Self::behind(|_| {});
        script.label(STORY);
        script
    }

    /// A script whose `main` runs `opening` before the story starts, under no label yet.
    #[must_use]
    pub fn behind(opening: impl FnOnce(&mut Self)) -> Self {
        let mut script = Self {
            code: Vec::new(),
            data: Vec::new(),
            functions: Vec::new(),
            labels: Vec::new(),
            variables: Vec::new(),
            messages: Vec::new(),
            message_index: Vec::new(),
            page: Page::Clear,
            compiled: 0,
        };
        for (name, id) in NATIVES {
            script.functions.push(Function {
                name: name.to_owned(),
                id: id.into(),
                offset: 0,
            });
        }
        // As the real script's, the functions stand before `main`; a function at 0 would be a native.
        script.code.push(END);
        for (message, name, words) in SENDERS.into_iter().chain([MOVIE]) {
            script.function(message, name, words);
        }
        script.name_here("main");
        opening(&mut script);
        let call = script.code.len();
        script.code.extend([CALL, 0, 0, 0, 0, POP, END]);
        let scenario = script.define("maliescenario");
        script.code[call + 1..call + 5].copy_from_slice(&scenario.to_le_bytes());
        script.code.extend([ENTER, 0, 0, 0, 0]);
        script
    }

    fn function(&mut self, message: u32, name: &str, words: Words) {
        self.define(name);
        self.code.extend([ENTER, 0, 0, 0, 0]);
        // The last argument is pushed first. An argument stands past the frame pointer and the return address.
        let (first, second, arguments) = match words {
            Words::None => (None, None, 0),
            Words::First => (Some(8), None, 4),
            Words::Second => (None, Some(8), 4),
            Words::Both => (Some(8), Some(12), 8),
        };
        for argument in [second, first] {
            self.push(argument.unwrap_or(0));
            if argument.is_some() {
                self.code.push(ARGUMENT);
            }
        }
        self.send_pushed(message, 4);
        self.push(0);
        self.code.extend([LEAVE, arguments]);
    }

    /// A script function that starts here, with the label the real script gives each.
    fn define(&mut self, name: &str) -> u32 {
        let id = offset(self.functions.len());
        self.functions.push(Function {
            name: name.to_owned(),
            id,
            offset: self.here(),
        });
        self.name_here(name);
        id
    }

    fn name_here(&mut self, name: &str) {
        let offset = self.here();
        self.labels.push(Label {
            name: name.to_owned(),
            offset,
        });
    }

    fn push(&mut self, value: u32) {
        self.code.push(PUSH);
        self.code.extend(value.to_le_bytes());
    }

    /// `FrameLayer_SendMessage` with the window and `message` ahead of the words already pushed.
    fn send_pushed(&mut self, message: u32, arguments: u8) {
        self.push(100);
        self.push(message - 100);
        self.code.push(ADD);
        self.push(WINDOW);
        self.code
            .extend([LOAD, CALL_NATIVE, SEND_MESSAGE, arguments, POP]);
    }

    /// Where the next instruction goes.
    #[must_use]
    pub fn here(&self) -> u32 {
        offset(self.code.len())
    }

    /// `text` as a constant: its address, as a native takes it.
    pub fn string(&mut self, text: &str) -> u32 {
        let at = offset(self.data.len());
        self.data
            .extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        vm::DATA_BASE + at
    }

    /// The next message's text, ended here. A message without one has no letters.
    pub fn text(&mut self, text: &str) -> &mut Self {
        let start = offset(self.messages.len());
        self.messages
            .extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        self.message_index.push(start..offset(self.messages.len()));
        self
    }

    /// A variable of the test's at `address`.
    ///
    /// # Panics
    /// When it lies past the test's own memory.
    pub fn variable(&mut self, name: &str, class: u32, address: u32) -> &mut Self {
        assert!(address < OWN_MEMORY, "{name} lies past a test's own memory");
        self.variables.push(Variable {
            name: name.to_owned(),
            class,
            address,
            size: 4,
            convention: 0,
        });
        self
    }

    /// Message `message` with its two words, through the function the real script sends it by.
    ///
    /// # Panics
    /// When the real script has no function for it, or the page's messages come out of order.
    pub fn send(&mut self, message: u32, first: u32, second: u32) -> &mut Self {
        if SENT_DIRECTLY.contains(&message) {
            self.push(second);
            self.push(first);
            self.send_pushed(message, 4);
            return self;
        }
        let (_, name, words) = SENDERS
            .into_iter()
            .chain([MOVIE])
            .find(|&(number, ..)| number == message)
            .unwrap_or_else(|| panic!("the real script sends no message {message}"));
        self.page = match (message, self.page) {
            (224, Page::Clear) | (221, Page::Out) => Page::Joined,
            (223, Page::Joined) => Page::Out,
            // Two of the real pages hold no message.
            (220, Page::Out | Page::Clear) => Page::Turned,
            (222, Page::Turned | Page::Clear) => Page::Clear,
            (220..=224, page) => panic!("{name} on a page that is {page:?}"),
            (_, page) => page,
        };
        match words {
            Words::None => {}
            Words::First => self.push(first),
            Words::Second => self.push(second),
            Words::Both => {
                self.push(second);
                self.push(first);
            }
        }
        let id = self.functions.iter().find(|known| known.name == name);
        let id = id.map_or(0, |function| function.id);
        self.code.push(CALL);
        self.code.extend(id.to_le_bytes());
        self.code.push(POP);
        self
    }

    /// `message`'s page: shown whole, a wait, cleared.
    pub fn page(&mut self, message: u32) -> &mut Self {
        self.segments(message, 1)
    }

    /// `message`'s page in `count` segments, a click pause after each but the last.
    pub fn segments(&mut self, message: u32, count: usize) -> &mut Self {
        self.message(message);
        for _ in 1..count {
            self.out().pause();
        }
        self.out().turn()
    }

    /// `_ms_message`: `message` joins the page.
    pub fn message(&mut self, message: u32) -> &mut Self {
        self.send(224, 0, message)
    }

    /// `_ms_out`: the page's next segment shows.
    pub fn out(&mut self) -> &mut Self {
        self.send(223, 0, 0)
    }

    /// `_ms_pause`: a click pause inside a page.
    pub fn pause(&mut self) -> &mut Self {
        self.send(221, 0, 0)
    }

    /// `_ms_page` and `_ms_clear`: the page's end.
    pub fn turn(&mut self) -> &mut Self {
        self.send(220, 0, 0).send(222, 0, 0)
    }

    pub fn tag(&mut self, text: &str) -> &mut Self {
        let text = self.string(text);
        self.push(text);
        self.code.extend([CALL_NATIVE, TAG, 1, POP]);
        self
    }

    pub fn tags(&mut self, tags: &[&str]) -> &mut Self {
        for tag in tags {
            self.tag(tag);
        }
        self
    }

    /// `MALIE_WAIT`.
    pub fn wait(&mut self, ms: u32) -> &mut Self {
        self.send(106, ms, 0)
    }

    /// `MALIE_MOVIE`.
    pub fn film(&mut self, name: &str) -> &mut Self {
        let name = self.string(name);
        self.send(240, 0, name)
    }

    /// `MALIE_NAME`: who speaks.
    pub fn speaker(&mut self, name: &str) -> &mut Self {
        let name = self.string(name);
        self.send(172, 0, name)
    }

    pub fn voice(&mut self, name: &str) -> &mut Self {
        let name = self.string(name);
        self.send(142, 0, name)
    }

    /// A story label, which says its name to the engine as the real ones do (`MALIE_LABLE`).
    pub fn label(&mut self, name: &str) -> &mut Self {
        self.silent_label(name);
        let name = self.string(name);
        self.send(250, 0, name)
    }

    /// A story label with no `MALIE_LABLE`, as 84 of the real ones and those a splice adds.
    pub fn silent_label(&mut self, name: &str) -> &mut Self {
        self.name_here(name);
        self
    }

    /// `MALIE_END`: the scenario ends and the title comes back.
    pub fn scenario_end(&mut self) -> &mut Self {
        self.send(1000, 0, 0)
    }

    /// A choice of `options`, each with whether the player can pick it. A pick's number is its place among them.
    pub fn choice(&mut self, options: &[(&str, bool)]) -> &mut Self {
        self.send(115, 0, 0);
        for (number, (text, enabled)) in (0..).zip(options) {
            let text = self.string(text);
            let word = if *enabled { ENABLED | number } else { number };
            self.send(116, word, text);
        }
        self.send(117, 0, 0).result();
        self.push(PICKED);
        self.code.extend([STORE, POP]);
        let on = self.jump();
        self.land(on)
    }

    /// Runs `arm` when the last choice's pick was option `number`.
    pub fn picked(&mut self, number: u32, arm: impl FnOnce(&mut Self)) -> &mut Self {
        self.push(PICKED);
        self.code.push(LOAD);
        self.push(number);
        self.code.push(EQUAL);
        let past = self.unless();
        arm(self);
        self.land(past)
    }

    /// Leaves `System_GetResult`'s value on the stack.
    pub fn result(&mut self) -> &mut Self {
        self.code.extend([CALL_NATIVE, GET_RESULT, 0]);
        self
    }

    /// Leaves the variable at `address` on the stack.
    pub fn load(&mut self, address: u32) -> &mut Self {
        self.push(address);
        self.code.push(LOAD);
        self
    }

    pub fn set(&mut self, address: u32, value: u32) -> &mut Self {
        self.push(value);
        self.push(address);
        self.code.extend([STORE, POP]);
        self
    }

    pub fn dialog(&mut self, number: u32) -> &mut Self {
        self.push(number);
        self.code.extend([CALL_NATIVE, OPEN_DIALOG, 1, POP]);
        self
    }

    /// The script stops here.
    pub fn stop(&mut self) -> &mut Self {
        self.code.push(END);
        self
    }

    pub fn jump(&mut self) -> Ahead {
        self.ahead(JUMP)
    }

    /// Jumps when the value on the stack is 0, and goes on past a `$L` label when not, as the compiler writes an `if`.
    pub fn unless(&mut self) -> Ahead {
        let past = self.ahead(JUMP_IF_CLEAR);
        let on = self.jump();
        self.land(on);
        past
    }

    /// Jumps when the value on the stack is set.
    pub fn when(&mut self) -> Ahead {
        self.ahead(JUMP_IF_SET)
    }

    fn ahead(&mut self, opcode: u8) -> Ahead {
        self.code.extend([opcode, 0, 0, 0, 0]);
        Ahead(self.code.len() - 4)
    }

    /// `ahead` leads here, under a `$L` label of the compiler's.
    pub fn land(&mut self, ahead: Ahead) -> &mut Self {
        let here = self.here();
        self.code[ahead.0..ahead.0 + 4].copy_from_slice(&here.to_le_bytes());
        self.name_here(&format!("$L{:08}", self.compiled));
        self.compiled += 1;
        self
    }

    /// Jumps to code already written.
    pub fn back_to(&mut self, target: u32) -> &mut Self {
        self.code.push(JUMP);
        self.code.extend(target.to_le_bytes());
        self
    }

    /// The script, its story ended by `maliescenario`'s return and `system_onInit` after it, as the real one's.
    ///
    /// # Panics
    /// When a page is left open.
    #[must_use]
    pub fn build(&mut self) -> Exec {
        assert_eq!(self.page, Page::Clear, "the script leaves a page open");
        self.push(0);
        self.code.extend([LEAVE, 0]);
        self.name_here("system_onInit");
        self.code.push(END);
        Exec {
            variables: self.variables.clone(),
            memory_size: MEMORY_SIZE,
            functions: self.functions.clone(),
            labels: self.labels.clone(),
            data: self.data.clone(),
            code: self.code.clone(),
            message_index: self.message_index.clone(),
            messages: self.messages.clone(),
        }
    }
}
