//! The Amantes amentes scenes the 18+ script lacks, spliced into it (`research/splice.md`).
//!
//! They are the five extra stories, the `re_13_2` branch behind the flag `g_hint`, the tail of `re_13_13_e2`, and the
//! stores of the flags that unlock them. Six branches of the 18+ script also test the route picked at New Game
//! (`research/route-select.md`). It lives here because it turns one [`Exec`] into another and reads no file;
//! `install` calls it for the Vita's `game.dat` and for the desktop.
//!
//! Everything new follows the end of its section, so no offset, index or address of the 18+ script moves. The only
//! edits in place are jumps out to a stub. With no flag set and no route picked, an 18+ label therefore plays as before, the closing
//! seconds of `re_13_13_e2` apart.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::exec::{Exec, Label, Variable};

const JMP: u8 = 0x00;
const JNZ: u8 = 0x01;
const JZ: u8 = 0x02;
const CALL_ID_32: u8 = 0x03;
const CALL_ID_8: u8 = 0x04;
const EQ: u8 = 0x25;
const LOAD: u8 = 0x06;
const STORE: u8 = 0x07;
const DATA_8: u8 = 0x09;
const DATA_16: u8 = 0x0A;
const DATA_32: u8 = 0x0C;
const PUSH_32: u8 = 0x0D;
const POP: u8 = 0x0E;
const PUSH_8: u8 = 0x11;
const CALL: u8 = 0x2D;

const JMP_LEN: usize = 5;

/// Blocks copied whole, each from its first label up to the label after it. The first is the five extras, back to back.
const EXTRAS: [&str; 2] = ["r_we", "r_1"];
const BRANCH: [&str; 2] = ["re_13_2", "system_onInit"];

/// While this flag is set, the wait that closes `re_13_13_q`, just before this label, goes on to [`BRANCH`].
const BRANCH_FLAG: &str = "g_hint";
const BRANCH_ELSE: &str = "re_13_13_d";
const BRANCH_WAIT_MS: u32 = 4000;

/// The tail of `re_13_13_e2`: the bytes before `re_13_13_f` in the Amantes amentes script, and the 18+ script's own
/// closing sound stop, whose first instruction, `push 3000`, becomes the jump to it.
const TAIL_OF: &str = "re_13_13_e2";
const TAIL_BEFORE: &str = "re_13_13_f";
const TAIL_LEN: u32 = 0x1417;
const TAIL_HOOK: u32 = 0x0023_2363;
const TAIL_HOOK_PUSH: u32 = 3000;

/// A flag to store 1 in, and the flag that must be set for it, if any.
type FlagStore = (&'static str, Option<&'static str>);

/// The flags the Amantes amentes script stores at the head of a label.
const FLAG_STORES: [(&str, &[FlagStore]); 6] = [
    ("r_1_1_j", &[("g_wolf", None)]),
    ("r_6_6_r", &[("g_morgen", None)]),
    ("r_6_6_t", &[("g_morgen", None)]),
    ("ke_13_ke_13u", &[("g_segen", None)]),
    ("ma_13_13_ed", &[("g_amor", None)]),
    (
        "re_13_13_ed",
        &[("g_amanti", Some("g_re_13_2")), ("g_ru", None)],
    ),
];

/// The scenario variable the route dialog writes, 0 for New Game's own button, and each route's value in it.
pub const ROUTE: &str = "route";
const MARIE: u32 = 1;
const KASUMI: u32 = 2;
const KEI: u32 = 3;
const REA: u32 = 4;

/// A branch the picked route decides once the 18+ script's own locks (`g_ex`, `g_ma`, `kasumi`) have let the reader by.
struct RouteSite {
    label: &'static str,
    /// Where the label's last lock test leads when it holds nothing back: the branch's own compare or choice.
    at: u32,
    /// The label each route goes to; any other value takes the branch as it was.
    picks: &'static [(u32, &'static str)],
}

/// The old port's six (`git show a9707ce`). `ka_7_kk_7n` needs none: `kasumi` is 0 whenever a pick got to `ka_7_kk_7m`.
const ROUTE_SITES: [RouteSite; 6] = [
    RouteSite {
        label: "r_6_test",
        at: 0x0007_787D,
        picks: &[
            (MARIE, "r_6_6_s"),
            (KASUMI, "r_6_6_q"),
            (KEI, "r_6_6_q"),
            (REA, "r_6_6_s"),
        ],
    },
    RouteSite {
        label: "ka_7_kk_7k",
        at: 0x0008_7B71,
        picks: &[(KASUMI, "ka_7_kk_7k2"), (KEI, "ka_7_kk_7m")],
    },
    RouteSite {
        label: "ma_7_h07",
        at: 0x0009_3057,
        picks: &[(MARIE, "ma_7_ma_7d"), (REA, "ma_7_ma_7c")],
    },
    RouteSite {
        label: "ma_7_ma_7i",
        at: 0x0009_CE02,
        picks: &[(MARIE, "ma_7_ma_7i3"), (REA, "ma_7_ma_7i2")],
    },
    RouteSite {
        label: "ma_7_ma_7j",
        at: 0x0009_E40D,
        picks: &[(MARIE, "ma_7_ma_7k"), (REA, "ma_7_ma_7l")],
    },
    RouteSite {
        label: "ma_7_ma_7m",
        at: 0x0009_F21D,
        picks: &[(MARIE, "ma_7_ma_7n"), (REA, "ma_7_ma_7o")],
    },
];

/// While this global is set, each [`Cut`] plays the Amantes amentes script's version. It is this splice's own: neither
/// script has it.
pub const ALL_AGES: &str = "g_all_ages";
/// A global's class in the variable table.
const GLOBAL: u32 = 3;

/// A run of 18+ code that [`ALL_AGES`] passes (`research/all-ages-scenes.md`).
struct Cut {
    /// The 18+ label the run starts in, which the pages of the version played instead count as.
    label: &'static str,
    at: u32,
    /// Where the 18+ script goes on, in both editions' ways.
    resume: u32,
    /// The Amantes amentes code that stands there, if any.
    instead: Option<Range<u32>>,
}

const CUTS: [Cut; 17] = [
    Cut {
        label: "r_3v2",
        at: 0x0004_2851,
        resume: 0x0004_18BC,
        instead: None,
    },
    Cut {
        label: "ka_7_h02",
        at: 0x0007_BDA9,
        resume: 0x0007_C7EA,
        instead: None,
    },
    Cut {
        label: "ka_7_kk_7m",
        at: 0x0008_92AE,
        resume: 0x0008_B86C,
        instead: Some(0x000C_6CE3..0x000C_7B88),
    },
    Cut {
        label: "ma_7_7_b",
        at: 0x0009_1492,
        resume: 0x0009_2D6F,
        instead: Some(0x000C_D956..0x000C_D9CA),
    },
    Cut {
        label: "ma_7_ma_7c",
        at: 0x0009_3070,
        resume: 0x0009_5554,
        instead: Some(0x000C_DCD3..0x000C_E538),
    },
    Cut {
        label: "ma_7_ma_7d",
        at: 0x0009_5967,
        resume: 0x0009_5D3B,
        instead: Some(0x000C_E9B9..0x000C_EC34),
    },
    Cut {
        label: "ka_8_ka_08b",
        at: 0x000A_0192,
        resume: 0x000A_01BB,
        instead: None,
    },
    Cut {
        label: "ka_8_h03",
        at: 0x000A_951A,
        resume: 0x000A_9A6E,
        instead: Some(0x000E_23C0..0x000E_2659),
    },
    Cut {
        label: "ke_8_ke_8a",
        at: 0x000A_AFB2,
        resume: 0x000A_B021,
        instead: Some(0x000E_3C2A..0x000E_3C6A),
    },
    Cut {
        label: "r_ru_h08",
        at: 0x000B_A2DC,
        resume: 0x000B_D90A,
        instead: Some(0x000F_2F8B..0x000F_39F3),
    },
    Cut {
        label: "r_ru_h09",
        at: 0x000C_7A8E,
        resume: 0x000C_9977,
        instead: Some(0x000F_DB56..0x000F_F5C2),
    },
    Cut {
        label: "ka_9_h04",
        at: 0x000E_ADCA,
        resume: 0x000E_B790,
        instead: Some(0x0012_0521..0x0012_0DB6),
    },
    Cut {
        label: "ke_10_ke_10e3",
        at: 0x0013_7419,
        resume: 0x0013_7CA2,
        instead: Some(0x0016_D46C..0x0016_D59A),
    },
    Cut {
        label: "ke_10_ke_10e3",
        at: 0x0013_8E64,
        resume: 0x0013_DD62,
        instead: Some(0x0016_E736..0x0016_E7F7),
    },
    Cut {
        label: "ka_11",
        at: 0x0016_8981,
        resume: 0x0016_F76E,
        instead: Some(0x0019_9993..0x0019_9D4B),
    },
    Cut {
        label: "ma_11_11_j",
        at: 0x0018_4F44,
        resume: 0x0018_8A41,
        instead: Some(0x001A_F755..0x001A_F772),
    },
    Cut {
        label: "re_11_11_b",
        at: 0x0019_7F0E,
        resume: 0x0019_991C,
        instead: Some(0x001B_EF24..0x001B_EF7B),
    },
];

/// Whose text a message is, once the splice stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    /// The 18+ script's outside its cuts, which both editions' ways show, and the other splices'.
    Shared,
    /// A cut's, shown with [`ALL_AGES`] unset.
    Adult,
    /// The version played instead, shown with [`ALL_AGES`] set.
    AllAges,
}

/// The 18+ script's messages inside each cut that has any, as the script numbers them.
const ADULT_MESSAGES: [Range<u32>; 15] = [
    4895..5178,
    9042..9063,
    10050..10245,
    10575..10731,
    10747..10989,
    11013..11031,
    12516..12528,
    13588..13879,
    14624..14785,
    16825..16845,
    21715..21755,
    21848..22268,
    24451..25016,
    26316..26620,
    27366..27510,
];
/// How many messages the versions played instead have: the script's last ones.
const ALL_AGES_MESSAGES: usize = 410;

/// The labels whose pages are part 18+ and part shared, so that one read mark cannot count both.
const SPLIT_LABELS: [&str; 14] = [
    "$L00000168",
    "ka_7_kk_7m",
    "ka_8_h03",
    "ka_9_h04",
    "ke_10_ke_10e3",
    "ma_11_11_j",
    "ma_11_h10",
    "ma_7_h07",
    "ma_7_h13",
    "ma_7_ma_7d",
    "r_ru_h09",
    "r_ru_ru_h01",
    "re_11_11_b",
    "re_11_re_h203_2",
];

/// Every label that holds 18+ pages or pictures: a save made there may show one.
const ADULT_LABELS: [&str; 31] = [
    "$L00000168",
    "ka_11_h05",
    "ka_11_kah2007",
    "ka_7_h02",
    "ka_7_h12",
    "ka_7_kk_7m",
    "ka_8_h03",
    "ka_8_ka_08b",
    "ka_9_h04",
    "ke_10_h12",
    "ke_10_ke_10e3",
    "ke_8_ke_8a",
    "ma_11_11_j",
    "ma_11_h10",
    "ma_7_h07",
    "ma_7_h13",
    "ma_7_ma_7d",
    "r_3v2_3_x",
    "r_3v2_h01",
    "r_ru_h08",
    "r_ru_h09",
    "r_ru_ru_h01",
    "re_11_11_b",
    "re_11_h11",
    "re_11_re_h203_1",
    "re_11_re_h203_2",
    "re_11_re_h203_a",
    "re_11_re_h203_b",
    "re_11_re_h203_c",
    "re_11_re_h203_d",
    "r_3v2",
];

/// The Amantes amentes script's own pictures whose names the 18+ archive gives to others, and the names they are kept
/// under.
///
/// The mount adds the files (`res::Vfs::mount_editions`) and the copied code draws them.
pub const RENAMED_PICTURES: [(&str, &str); 3] = [
    ("h18_a", "h18aa_a"),
    ("h21_a", "h21aa_a"),
    ("h21_b", "h21aa_b"),
];

/// Tells whose text each message of one script is.
#[derive(Clone, Copy, Debug)]
pub struct Editions {
    /// The first message of the versions played instead; none in a script this splice did not make.
    copied: Option<u32>,
}

impl Editions {
    #[must_use]
    pub fn of(exec: &Exec) -> Self {
        let first = exec.message_index.len().checked_sub(ALL_AGES_MESSAGES);
        Self {
            copied: exec
                .variable(ALL_AGES)
                .and(first)
                .and_then(|first| u32::try_from(first).ok()),
        }
    }

    #[must_use]
    pub fn edition(self, message: u32) -> Edition {
        match self.copied {
            Some(copied) if message >= copied => Edition::AllAges,
            Some(_) if ADULT_MESSAGES.iter().any(|cut| cut.contains(&message)) => Edition::Adult,
            _ => Edition::Shared,
        }
    }

    /// Whether the row `at` of `exec`'s labels is one that holds 18+ pages. The row a copied version's pages count under
    /// has the same name but follows it.
    #[must_use]
    pub fn adult_label(self, exec: &Exec, at: u32) -> bool {
        let Some(label) = exec.labels.get(at as usize) else {
            return false;
        };
        let first = || exec.labels.iter().position(|each| each.name == label.name);
        self.copied.is_some()
            && ADULT_LABELS.contains(&label.name.as_str())
            && first() == Some(at as usize)
    }

    /// Whether the pages of `label` are part 18+ and part shared.
    #[must_use]
    pub fn splits(self, label: &str) -> bool {
        self.copied.is_some() && SPLIT_LABELS.contains(&label)
    }
}

/// One instruction: its offset, its opcode, its first operand and its length.
#[derive(Clone, Copy)]
struct Op {
    at: u32,
    code: u8,
    operand: u32,
    len: u32,
}

impl Op {
    fn decode(code: &[u8], at: usize) -> Option<Self> {
        let opcode = *code.get(at)?;
        let (operand_bytes, len) = match opcode {
            JMP | JNZ | JZ | DATA_32 | PUSH_32 | CALL | 0x31 => (4, 5),
            CALL_ID_32 => (4, 6),
            CALL_ID_8 => (1, 3),
            DATA_16 => (2, 3),
            DATA_8 | PUSH_8 | 0x33 => (1, 2),
            0..=0x33 => (0, 1),
            _ => return None,
        };
        let bytes = code.get(at..at + len)?;
        let mut operand = [0; 4];
        operand[..operand_bytes].copy_from_slice(&bytes[1..=operand_bytes]);
        Some(Self {
            at: u32::try_from(at).ok()?,
            code: opcode,
            operand: u32::from_le_bytes(operand),
            len: u32::try_from(len).ok()?,
        })
    }

    const fn is_jump(self) -> bool {
        matches!(self.code, JMP | JNZ | JZ)
    }

    const fn is_data(self) -> bool {
        matches!(self.code, DATA_8 | DATA_16 | DATA_32)
    }

    const fn is_push(self) -> bool {
        matches!(self.code, PUSH_8 | PUSH_32)
    }
}

fn decode(code: &[u8]) -> Result<Vec<Op>, String> {
    let mut ops = Vec::new();
    let mut at = 0;
    while at < code.len() {
        let op = Op::decode(code, at).ok_or_else(|| format!("no instruction at {at:#x}"))?;
        at += op.len as usize;
        ops.push(op);
    }
    Ok(ops)
}

fn push_op(code: &mut Vec<u8>, opcode: u8, operand: u32) {
    code.push(opcode);
    code.extend_from_slice(&operand.to_le_bytes());
}

fn len_u32(bytes: &[u8]) -> Result<u32, String> {
    u32::try_from(bytes.len()).map_err(|_| "a script section passes 4 GiB".to_owned())
}

fn label(exec: &Exec, name: &str) -> Result<u32, String> {
    exec.labels
        .iter()
        .find(|label| label.name == name)
        .map(|label| label.offset)
        .ok_or_else(|| format!("no label {name}"))
}

fn function(exec: &Exec, name: &str) -> Result<u32, String> {
    exec.function(name)
        .map(|function| function.id)
        .ok_or_else(|| format!("no function {name}"))
}

/// A copied constant, its pictures by the names of [`RENAMED_PICTURES`].
fn with_renamed_pictures(units: &[u16]) -> Vec<u16> {
    let Ok(mut text) = String::from_utf16(units) else {
        return units.to_vec();
    };
    for (name, kept) in RENAMED_PICTURES {
        text = text.replace(name, kept);
    }
    text.encode_utf16().collect()
}

/// Whether a symbol names variable memory: a function's or native's row holds its id in the address.
fn in_memory(exec: &Exec, variable: &Variable) -> bool {
    variable.convention == 1 && variable.class != 4 && exec.function(&variable.name).is_none()
}

/// `fabula`, the 18+ script, with the Amantes amentes scenes of `amantes` spliced in.
///
/// # Errors
/// When either script is not the one this splice was made for: a label, function or variable is absent, a seam holds
/// other code, or a copied block reaches outside itself.
pub fn splice(fabula: Exec, amantes: &Exec) -> Result<Exec, String> {
    let mut splicer = Splicer::new(fabula, amantes)?;
    for (_, stores) in FLAG_STORES {
        for (flag, when) in stores {
            splicer.declare(flag)?;
            when.map_or(Ok(()), |when| splicer.declare(when))?;
        }
    }
    splicer.copy(label(amantes, EXTRAS[0])?..label(amantes, EXTRAS[1])?)?;
    splicer.splice_tail()?;
    splicer.splice_branch()?;
    for (label, stores) in FLAG_STORES {
        splicer.store_flags(label, stores)?;
    }
    splicer.declare(ROUTE)?;
    for site in &ROUTE_SITES {
        splicer.test_route(site)?;
    }
    splicer.declare_all_ages();
    for cut in &CUTS {
        splicer.cut(cut)?;
    }
    Ok(splicer.out)
}

struct Splicer<'a> {
    amantes: &'a Exec,
    amantes_ops: Vec<Op>,
    /// Variable names of the Amantes amentes script by address.
    amantes_variables: HashMap<u32, &'a str>,
    amantes_functions: HashMap<u32, &'a str>,
    amantes_message: u32,
    out: Exec,
    /// Where the 18+ script's own instructions start, and where its jumps and labels lead.
    starts: HashSet<u32>,
    entered: HashSet<u32>,
    /// The new index of each copied message, and the new offset of each copied constant.
    messages: HashMap<u32, u32>,
    data: HashMap<u32, u32>,
}

impl<'a> Splicer<'a> {
    fn new(fabula: Exec, amantes: &'a Exec) -> Result<Self, String> {
        let ops = decode(&fabula.code)?;
        let jumps = ops.iter().filter(|op| op.is_jump()).map(|op| op.operand);
        let labels = fabula.labels.iter().map(|label| label.offset);
        Ok(Self {
            amantes,
            amantes_ops: decode(&amantes.code)?,
            amantes_variables: amantes
                .variables
                .iter()
                .filter(|variable| in_memory(amantes, variable))
                .map(|variable| (variable.address, variable.name.as_str()))
                .collect(),
            amantes_functions: amantes
                .functions
                .iter()
                .map(|function| (function.id, function.name.as_str()))
                .collect(),
            amantes_message: function(amantes, "_ms_message")?,
            starts: ops.iter().map(|op| op.at).collect(),
            entered: jumps.chain(labels).collect(),
            out: fabula,
            messages: HashMap::new(),
            data: HashMap::new(),
        })
    }

    /// Declares an Amantes amentes variable after the 18+ script's variables, unless it has one of that name.
    fn declare(&mut self, name: &str) -> Result<(), String> {
        if self.out.variable(name).is_some() {
            return Ok(());
        }
        let variable = self
            .amantes
            .variable(name)
            .ok_or_else(|| format!("no variable {name}"))?;
        self.out.variables.push(Variable {
            address: self.out.memory_size,
            ..variable.clone()
        });
        self.out.memory_size += variable.size;
        Ok(())
    }

    fn address(&self, name: &str) -> Result<u32, String> {
        self.out
            .variable(name)
            .map(|variable| variable.address)
            .ok_or_else(|| format!("no variable {name}"))
    }

    fn message(&mut self, index: u32) -> Result<u32, String> {
        if let Some(&moved) = self.messages.get(&index) {
            return Ok(moved);
        }
        let text = self
            .amantes
            .message_index
            .get(index as usize)
            .and_then(|range| {
                self.amantes
                    .messages
                    .get(range.start as usize..range.end as usize)
            })
            .ok_or_else(|| format!("no message {index}"))?;
        let start = len_u32(&self.out.messages)?;
        self.out.messages.extend_from_slice(text);
        let end = len_u32(&self.out.messages)?;
        self.out.messages.extend_from_slice(&[0, 0]);
        let moved = u32::try_from(self.out.message_index.len()).map_err(|_| "too many messages")?;
        self.out.message_index.push(start..end);
        self.messages.insert(index, moved);
        Ok(moved)
    }

    fn constant(&mut self, offset: u32) -> Result<u32, String> {
        if let Some(&moved) = self.data.get(&offset) {
            return Ok(moved);
        }
        let units = self
            .amantes
            .data_utf16(offset)
            .ok_or_else(|| format!("no constant at {offset:#x}"))?;
        let units = with_renamed_pictures(&units);
        let moved = len_u32(&self.out.data)?;
        self.out
            .data
            .extend(units.iter().chain(&[0]).flat_map(|unit| unit.to_le_bytes()));
        self.data.insert(offset, moved);
        Ok(moved)
    }

    /// The pushed operand of `op` as the 18+ script needs it, when `next` takes it as an address or a message index.
    fn pushed(&mut self, op: Op, next: Option<&Op>) -> Result<Option<u32>, String> {
        let Some(next) = next.filter(|_| op.is_push()) else {
            return Ok(None);
        };
        match next.code {
            LOAD | STORE => {
                let name = self
                    .amantes_variables
                    .get(&op.operand)
                    .ok_or_else(|| format!("no variable at {:#x}", op.operand))?;
                self.address(name).map(Some)
            }
            CALL if next.operand == self.amantes_message => self.message(op.operand).map(Some),
            _ => Ok(None),
        }
    }

    fn called(&self, id: u32) -> Result<u32, String> {
        let name = self
            .amantes_functions
            .get(&id)
            .ok_or_else(|| format!("no function {id}"))?;
        function(&self.out, name)
    }

    /// [`Splicer::copy_code`], with the block's named labels.
    fn copy(&mut self, range: Range<u32>) -> Result<u32, String> {
        let start = len_u32(&self.out.code)?;
        let placed = self.copy_code(range)?;
        for label in &self.amantes.labels {
            let Some(&offset) = placed.get(&label.offset) else {
                continue;
            };
            // The compiler's own `$L` labels are jump targets, which no code names.
            if label.name.starts_with('$') {
                continue;
            }
            if self.out.labels.iter().any(|known| known.name == label.name) {
                return Err(format!("both scripts have label {}", label.name));
            }
            self.out.labels.push(Label {
                name: label.name.clone(),
                offset,
            });
        }
        Ok(start)
    }

    /// Copies the Amantes amentes code in `range` to the end of the 18+ code, relocated, and returns where each
    /// instruction went. Relocated operands take the widest encoding, so none can overflow.
    fn copy_code(&mut self, range: Range<u32>) -> Result<HashMap<u32, u32>, String> {
        let index = |at: u32| {
            self.amantes_ops
                .binary_search_by_key(&at, |op| op.at)
                .map_err(|_| format!("{at:#x} is inside an instruction"))
        };
        let ops = self.amantes_ops[index(range.start)?..index(range.end)?].to_vec();
        let targets: HashSet<u32> = ops
            .iter()
            .filter(|op| op.is_jump())
            .map(|op| op.operand)
            .collect();

        let mut placed = HashMap::new();
        let mut jumps = Vec::new();
        for (n, &op) in ops.iter().enumerate() {
            placed.insert(op.at, len_u32(&self.out.code)?);
            let after_push = n
                .checked_sub(1)
                .is_some_and(|before| ops[before].is_push() && !targets.contains(&op.at));
            if matches!(op.code, LOAD | STORE) && !after_push {
                return Err(format!("the address of {:#x} is computed", op.at));
            }
            if op.code == CALL && op.operand == self.amantes_message && !after_push {
                return Err(format!("the message of {:#x} is computed", op.at));
            }
            let bytes = &self.amantes.code[op.at as usize..(op.at + op.len) as usize];
            if op.is_jump() {
                jumps.push((self.out.code.len() + 1, op.operand));
                self.out.code.extend_from_slice(bytes);
            } else if matches!(op.code, CALL | CALL_ID_32 | CALL_ID_8) {
                let opcode = if op.code == CALL { CALL } else { CALL_ID_32 };
                let id = self.called(op.operand)?;
                push_op(&mut self.out.code, opcode, id);
                if op.code != CALL {
                    self.out.code.extend(bytes.last());
                }
            } else if op.is_data() {
                let moved = self.constant(op.operand)?;
                push_op(&mut self.out.code, DATA_32, moved);
            } else if let Some(moved) = self.pushed(op, ops.get(n + 1))? {
                push_op(&mut self.out.code, PUSH_32, moved);
            } else {
                self.out.code.extend_from_slice(bytes);
            }
        }
        for (at, target) in jumps {
            let moved = placed
                .get(&target)
                .ok_or_else(|| format!("a jump leaves the block for {target:#x}"))?;
            self.out.code[at..at + 4].copy_from_slice(&moved.to_le_bytes());
        }
        Ok(placed)
    }

    /// Puts `stub` at the end of the code and a jump to it over `slot`, whole instructions of the 18+ script that
    /// nothing enters past the first.
    fn detour(&mut self, slot: Range<u32>, stub: &[u8]) -> Result<(), String> {
        let bad = |why: &str| Err(format!("{:#x}..{:#x} {why}", slot.start, slot.end));
        let bytes = slot.start as usize..slot.end as usize;
        if bytes.len() < JMP_LEN || bytes.end > self.out.code.len() {
            return bad("cannot hold a jump");
        }
        if !self.starts.contains(&slot.start) || !self.starts.contains(&slot.end) {
            return bad("cuts an instruction");
        }
        if (slot.start + 1..slot.end).any(|at| self.entered.contains(&at)) {
            return bad("is entered midway");
        }
        let mut jump = Vec::new();
        push_op(&mut jump, JMP, len_u32(&self.out.code)?);
        jump.resize(bytes.len(), POP);
        self.out.code.extend_from_slice(stub);
        self.out.code[bytes].copy_from_slice(&jump);
        Ok(())
    }

    /// Makes the pages of the code appended next count as `name`'s. The engine names a page's label, for its read mark
    /// and a save's title, by the last label before it, which would be the block copied before. The row stands on a byte
    /// no run reaches, as the VM reports a label each time a run steps on one.
    fn name_pages(&mut self, name: &str) -> Result<(), String> {
        self.out.labels.push(Label {
            name: name.to_owned(),
            offset: len_u32(&self.out.code)?,
        });
        self.out.code.push(POP);
        Ok(())
    }

    fn declare_all_ages(&mut self) {
        self.out.variables.push(Variable {
            name: ALL_AGES.to_owned(),
            class: GLOBAL,
            address: self.out.memory_size,
            size: 4,
            convention: 1,
        });
        self.out.memory_size += 4;
    }

    /// Detours the start of `cut` through the test of [`ALL_AGES`]: set, the version it names plays, then the 18+ script
    /// goes on where the cut ends.
    fn cut(&mut self, cut: &Cut) -> Result<(), String> {
        for at in [cut.at, cut.resume] {
            if !self.starts.contains(&at) {
                return Err(format!("{at:#x} of {} is inside an instruction", cut.label));
            }
        }
        let mut end = cut.at;
        while ((end - cut.at) as usize) < JMP_LEN {
            end += Op::decode(&self.out.code, end as usize)
                .ok_or_else(|| format!("{} is cut", cut.label))?
                .len;
        }
        let slot = cut.at..end;
        let instead = match &cut.instead {
            None => cut.resume,
            Some(range) => {
                self.name_pages(cut.label)?;
                let copy = len_u32(&self.out.code)?;
                self.copy_code(range.clone())?;
                push_op(&mut self.out.code, JMP, cut.resume);
                copy
            }
        };

        self.name_pages(cut.label)?;
        let mut stub = Vec::new();
        push_op(&mut stub, PUSH_32, self.address(ALL_AGES)?);
        stub.push(LOAD);
        push_op(&mut stub, JNZ, instead);
        stub.extend_from_slice(&self.out.code[slot.start as usize..slot.end as usize]);
        push_op(&mut stub, JMP, slot.end);
        self.detour(slot, &stub)
    }

    fn splice_tail(&mut self) -> Result<(), String> {
        let end = label(self.amantes, TAIL_BEFORE)?;
        let start = end
            .checked_sub(TAIL_LEN)
            .filter(|start| label(self.amantes, TAIL_OF).is_ok_and(|label| label < *start))
            .ok_or_else(|| format!("{TAIL_OF} is shorter than its tail"))?;
        let resume = label(&self.out, TAIL_BEFORE)?;
        let hook = TAIL_HOOK..TAIL_HOOK + 5;
        let held = Op::decode(&self.out.code, TAIL_HOOK as usize)
            .is_some_and(|op| op.code == PUSH_32 && op.operand == TAIL_HOOK_PUSH);
        if !held || !(label(&self.out, TAIL_OF)?..resume).contains(&TAIL_HOOK) {
            return Err(format!("{TAIL_OF} does not close at {TAIL_HOOK:#x}"));
        }
        self.name_pages(TAIL_OF)?;
        let copy = self.copy(start..end)?;
        push_op(&mut self.out.code, JMP, resume);
        let mut stub = Vec::new();
        push_op(&mut stub, JMP, copy);
        self.detour(hook, &stub)
    }

    fn splice_branch(&mut self) -> Result<(), String> {
        let resume = label(&self.out, BRANCH_ELSE)?;
        let mut wait = Vec::new();
        push_op(&mut wait, PUSH_32, BRANCH_WAIT_MS);
        push_op(&mut wait, CALL, function(&self.out, "MALIE_WAIT")?);
        wait.push(POP);
        let start = resume
            .checked_sub(len_u32(&wait)?)
            .filter(|&start| self.out.code[start as usize..resume as usize] == wait)
            .ok_or_else(|| format!("no {BRANCH_WAIT_MS} ms wait before {BRANCH_ELSE}"))?;
        let flag = self.address(BRANCH_FLAG)?;
        let branch = self.copy(label(self.amantes, BRANCH[0])?..label(self.amantes, BRANCH[1])?)?;
        let mut stub = wait;
        push_op(&mut stub, PUSH_32, flag);
        stub.push(LOAD);
        push_op(&mut stub, JZ, resume);
        push_op(&mut stub, JMP, branch);
        self.detour(start..resume, &stub)
    }

    /// Detours the `out_debug` print at the head of label `name` through the stores of `stores`, then the print.
    fn store_flags(&mut self, name: &str, stores: &[FlagStore]) -> Result<(), String> {
        let mut head = Vec::new();
        let mut at = label(&self.out, name)? as usize;
        while head.len() < 6 {
            let op = Op::decode(&self.out.code, at).ok_or_else(|| format!("{name} is cut"))?;
            at += op.len as usize;
            head.push(op);
        }
        let print = function(&self.out, "out_debug")?;
        let opens = head[0].is_data()
            && head[1].code == CALL
            && head[1].operand == function(&self.out, "MALIE_LABLE")?
            && head[2].code == POP
            && head[3].is_data()
            && matches!(head[4].code, CALL_ID_8 | CALL_ID_32)
            && head[4].operand == print
            && head[5].code == POP;
        if !opens {
            return Err(format!("{name} does not open with its name's print"));
        }
        let slot = head[3].at..head[5].at + head[5].len;
        let stub_at = len_u32(&self.out.code)?;
        let mut stub = Vec::new();
        for (flag, when) in stores {
            let mut store = vec![PUSH_8, 1];
            push_op(&mut store, PUSH_32, self.address(flag)?);
            store.extend([STORE, POP]);
            if let Some(when) = when {
                push_op(&mut stub, PUSH_32, self.address(when)?);
                stub.push(LOAD);
                let past = stub_at + len_u32(&stub)? + 5 + len_u32(&store)?;
                push_op(&mut stub, JZ, past);
            }
            stub.extend(store);
        }
        stub.extend_from_slice(&self.out.code[slot.start as usize..slot.end as usize]);
        push_op(&mut stub, JMP, slot.end);
        self.detour(slot, &stub)
    }

    /// Puts the route tests of `site` behind its locks, before the branch's own instructions.
    fn test_route(&mut self, site: &RouteSite) -> Result<(), String> {
        let mut at = label(&self.out, site.label)?;
        let mut behind_lock = false;
        while at < site.at {
            let op = Op::decode(&self.out.code, at as usize)
                .ok_or_else(|| format!("{} is cut", site.label))?;
            behind_lock |= op.code == JZ && op.operand == site.at;
            at += op.len;
        }
        if !behind_lock || at != site.at {
            return Err(format!("no lock of {} leads to {:#x}", site.label, site.at));
        }
        while ((at - site.at) as usize) < JMP_LEN {
            at += Op::decode(&self.out.code, at as usize)
                .ok_or_else(|| format!("{} is cut", site.label))?
                .len;
        }
        let slot = site.at..at;

        let route = self.address(ROUTE)?;
        let stub_at = len_u32(&self.out.code)?;
        let mut stub = Vec::new();
        for &(value, target) in site.picks {
            push_op(&mut stub, PUSH_32, route);
            stub.push(LOAD);
            push_op(&mut stub, PUSH_32, value);
            stub.push(EQ);
            let mut taken = Vec::new();
            push_op(&mut taken, JMP, label(&self.out, target)?);
            let next = stub_at + len_u32(&stub)? + 5 + len_u32(&taken)?;
            push_op(&mut stub, JZ, next);
            stub.extend(taken);
        }
        stub.extend_from_slice(&self.out.code[slot.start as usize..slot.end as usize]);
        push_op(&mut stub, JMP, slot.end);
        self.detour(slot, &stub)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::Function;

    const FUNCTIONS: [&str; 6] = [
        "_ms_message",
        "MALIE_LABLE",
        "MALIE_WAIT",
        "MALIE_END",
        "sestop",
        "out_debug",
    ];

    /// A made-up script, assembled label by label; its function ids start at `ids`, so the two scripts' differ.
    struct Script {
        exec: Exec,
        ids: u32,
    }

    impl Script {
        fn new(ids: u32, variables: &[&str]) -> Self {
            let functions = FUNCTIONS
                .iter()
                .zip(ids..)
                .map(|(name, id)| Function {
                    name: (*name).to_owned(),
                    id,
                    offset: u32::from(*name != "out_debug"),
                })
                .collect();
            let variables: Vec<Variable> = variables
                .iter()
                .zip((0..).step_by(4))
                .map(|(name, address)| Variable {
                    name: (*name).to_owned(),
                    class: 3,
                    address,
                    size: 4,
                    convention: 1,
                })
                .collect();
            let exec = Exec {
                memory_size: u32::try_from(variables.len() * 4).unwrap(),
                variables,
                functions,
                labels: Vec::new(),
                data: Vec::new(),
                code: Vec::new(),
                message_index: Vec::new(),
                messages: Vec::new(),
            };
            Self { exec, ids }
        }

        fn at(&self) -> u32 {
            u32::try_from(self.exec.code.len()).unwrap()
        }

        fn call(&mut self, name: &str) {
            let n = FUNCTIONS.iter().position(|known| *known == name).unwrap();
            let id = self.ids + u32::try_from(n).unwrap();
            if name == "out_debug" {
                self.exec
                    .code
                    .extend([CALL_ID_8, u8::try_from(id).unwrap(), 1]);
            } else {
                push_op(&mut self.exec.code, CALL, id);
            }
            self.exec.code.push(POP);
        }

        /// A label as the compiler opens one: its name, then its name's print.
        fn label(&mut self, name: &str) {
            let offset = self.at();
            self.exec.labels.push(Label {
                name: name.to_owned(),
                offset,
            });
            for call in ["MALIE_LABLE", "out_debug"] {
                let data = u16::try_from(self.exec.data.len()).unwrap();
                let units = name.encode_utf16().chain([0]);
                self.exec.data.extend(units.flat_map(u16::to_le_bytes));
                self.exec.code.push(DATA_16);
                self.exec.code.extend(data.to_le_bytes());
                self.call(call);
            }
        }

        fn say(&mut self, text: &str) {
            let start = u32::try_from(self.exec.messages.len()).unwrap();
            let units = text.encode_utf16();
            self.exec.messages.extend(units.flat_map(u16::to_le_bytes));
            let end = u32::try_from(self.exec.messages.len()).unwrap();
            self.exec.messages.extend([0, 0]);
            let index = u8::try_from(self.exec.message_index.len()).unwrap();
            self.exec.message_index.push(start..end);
            self.exec.code.extend([PUSH_8, index]);
            self.call("_ms_message");
        }

        fn wait(&mut self, ms: u32, call: &str) {
            push_op(&mut self.exec.code, PUSH_32, ms);
            self.call(call);
        }

        /// Assembles `write` over the padding at `at`.
        fn place(&mut self, at: u32, write: impl Fn(&mut Self)) {
            let end = self.exec.code.len();
            write(self);
            let bytes = self.exec.code.split_off(end);
            self.exec.code[at as usize..][..bytes.len()].copy_from_slice(&bytes);
        }

        fn load(&mut self, name: &str) {
            let address = self.exec.variable(name).unwrap().address;
            self.exec
                .code
                .extend([PUSH_8, u8::try_from(address).unwrap(), LOAD]);
        }
    }

    fn fabula() -> Script {
        let mut script = Script::new(10, &["malie", "g_hint"]);
        for name in [
            "r_1_1_j",
            "r_6_6_r",
            "r_6_6_t",
            "ke_13_ke_13u",
            "ma_13_13_ed",
            "re_13_13_ed",
        ] {
            script.label(name);
            script.call("MALIE_END");
        }
        script.label("re_13_13_q");
        script.wait(BRANCH_WAIT_MS, "MALIE_WAIT");
        script.label("re_13_13_d");
        script.call("MALIE_END");
        for target in ROUTE_SITES.iter().flat_map(|site| site.picks) {
            if label(&script.exec, target.1).is_err() {
                script.label(target.1);
                script.call("MALIE_END");
            }
        }
        // Each branch: `malie` set is its lock.
        for site in &ROUTE_SITES {
            script.exec.code.resize(site.at as usize - 64, POP);
            script.label(site.label);
            script.load("malie");
            push_op(&mut script.exec.code, JZ, site.at);
            script.say("locked");
            script.call("MALIE_END");
            script.exec.code.resize(site.at as usize, POP);
            script.say("its own branch");
            script.call("MALIE_END");
        }
        script.label("re_13_13_e2");
        script.say("the 18+ end");
        push_op(&mut script.exec.code, JMP, TAIL_HOOK);
        script.exec.code.resize(TAIL_HOOK as usize, POP);
        script.wait(TAIL_HOOK_PUSH, "sestop");
        script.label("re_13_13_f");
        script.call("MALIE_END");
        for cut in &CUTS {
            script.exec.labels.push(Label {
                name: cut_start(cut),
                offset: cut.at,
            });
            script.place(cut.at, |script| {
                script.say("its 18+ way");
                push_op(&mut script.exec.code, JMP, cut.resume);
            });
            script.place(cut.resume, |script| {
                script.say("both ways");
                script.call("MALIE_END");
            });
        }
        script
    }

    fn cut_start(cut: &Cut) -> String {
        format!("cut {:#x}", cut.at)
    }

    fn amantes() -> Script {
        let flags = [
            "malie",
            "makina",
            "g_wolf",
            "g_morgen",
            "g_segen",
            "g_amor",
            "g_amanti",
            "g_ru",
            "g_re_13_2",
            "route",
        ];
        let mut script = Script::new(40, &flags);
        script.label("r_we");
        script.load("malie");
        script.exec.code.push(POP);
        script.say("the extra");
        let jump = script.at() + 5 + 1;
        push_op(&mut script.exec.code, JMP, jump);
        script.exec.code.push(0x05);
        script.call("MALIE_END");
        script.label("r_1");
        script.label("re_13_13_e2");
        let tail = script.at();
        script.say("the tail");
        let end = tail + TAIL_LEN;
        push_op(&mut script.exec.code, JMP, end - 1);
        script.exec.code.resize(end as usize, POP);
        *script.exec.code.last_mut().unwrap() = 0x0F;
        script.label("re_13_13_f");
        script.label("re_13_2");
        script.say("the branch");
        script.call("MALIE_END");
        script.label("system_onInit");
        for range in CUTS.iter().filter_map(|cut| cut.instead.as_ref()) {
            script.exec.code.resize(range.start as usize, POP);
            script.say("its all-ages way");
            script.exec.code.resize(range.end as usize, 0x0F);
        }
        script.exec.code.push(POP);
        script
    }

    /// What a run from `label` shows, with the flags `set`: each call by name with what it was given, up to the script's
    /// end; then the flags it left set.
    fn play(exec: &Exec, name: &str, set: &[&str]) -> (Vec<String>, Vec<String>) {
        let set: Vec<(&str, u32)> = set.iter().map(|flag| (*flag, 1)).collect();
        play_with(exec, name, &set)
    }

    /// [`play`] with a value for each variable in `set`.
    fn play_with(exec: &Exec, name: &str, set: &[(&str, u32)]) -> (Vec<String>, Vec<String>) {
        let mut memory: HashMap<u32, u32> = set
            .iter()
            .map(|(name, value)| (exec.variable(name).unwrap().address, *value))
            .collect();
        let mut at = label(exec, name).unwrap();
        let mut stack = Vec::new();
        let mut shown = Vec::new();
        loop {
            let op = Op::decode(&exec.code, at as usize).unwrap();
            at += op.len;
            match op.code {
                JMP => at = op.operand,
                JZ | JNZ => {
                    if (stack.pop() == Some(0)) == (op.code == JZ) {
                        at = op.operand;
                    }
                }
                PUSH_8 | PUSH_32 | DATA_16 | DATA_32 => stack.push(op.operand),
                LOAD => {
                    let address = stack.pop().unwrap();
                    stack.push(memory.get(&address).copied().unwrap_or(0));
                }
                STORE => {
                    let address = stack.pop().unwrap();
                    memory.insert(address, *stack.last().unwrap());
                }
                POP => {
                    stack.pop().unwrap();
                }
                EQ => {
                    let [right, left] = [stack.pop().unwrap(), stack.pop().unwrap()];
                    stack.push(u32::from(left == right));
                }
                0x0F => {}
                CALL | CALL_ID_8 | CALL_ID_32 => {
                    let known = exec.functions.iter().find(|f| f.id == op.operand).unwrap();
                    let given = stack.last().copied();
                    let text =
                        |units: Option<Vec<u16>>| String::from_utf16(&units.unwrap()).unwrap();
                    match known.name.as_str() {
                        "MALIE_END" => break,
                        "_ms_message" => shown.push(text(exec.message_utf16(given.unwrap()))),
                        "MALIE_LABLE" => shown.push(text(exec.data_utf16(given.unwrap()))),
                        name => shown.push(format!(
                            "{name} {}",
                            if name == "out_debug" {
                                text(exec.data_utf16(given.unwrap()))
                            } else {
                                given.unwrap().to_string()
                            }
                        )),
                    }
                }
                code => panic!("opcode {code:#x} at {:#x}", op.at),
            }
        }
        let left = exec
            .variables
            .iter()
            .filter(|variable| memory.get(&variable.address) == Some(&1))
            .map(|variable| variable.name.clone())
            .collect();
        (shown, left)
    }

    fn spliced() -> Exec {
        let out = splice(fabula().exec, &amantes().exec).unwrap();
        assert_eq!(Exec::parse(&out.to_bytes().unwrap()).unwrap(), out);
        out
    }

    #[test]
    fn an_extra_plays_in_the_18_plus_script() {
        let (shown, _) = play(&spliced(), "r_we", &[]);
        assert_eq!(shown, ["r_we", "out_debug r_we", "the extra"]);
    }

    #[test]
    fn the_scenes_tail_plays_between_its_18_plus_text_and_the_credits() {
        let (shown, _) = play(&spliced(), "re_13_13_e2", &[]);
        assert_eq!(
            shown[2..],
            [
                "the 18+ end",
                "the tail",
                "re_13_13_f",
                "out_debug re_13_13_f"
            ]
        );
    }

    #[test]
    fn the_tails_pages_belong_to_its_scene_and_the_scene_still_starts_at_its_own_label() {
        let out = spliced();
        let fabula = fabula().exec;
        let extras_end = label(&out, "r_we").unwrap();
        let after = out
            .labels
            .iter()
            .filter(|label| label.offset > extras_end)
            .min_by_key(|label| label.offset);
        assert_eq!(after.unwrap().name, TAIL_OF);
        assert_eq!(label(&out, TAIL_OF), label(&fabula, TAIL_OF));
    }

    #[test]
    fn the_branch_is_entered_only_with_the_hint_flag() {
        let out = spliced();
        let (off, _) = play(&out, "re_13_13_q", &[]);
        assert_eq!(off, play(&fabula().exec, "re_13_13_q", &[]).0);
        let (on, _) = play(&out, "re_13_13_q", &["g_hint"]);
        assert_eq!(
            on[2..],
            [
                "MALIE_WAIT 4000",
                "re_13_2",
                "out_debug re_13_2",
                "the branch"
            ]
        );
    }

    #[test]
    fn a_routes_end_unlocks_its_extra_and_shows_what_it_showed() {
        let out = spliced();
        for (label, flags) in [
            ("r_1_1_j", vec!["g_wolf"]),
            ("r_6_6_t", vec!["g_morgen"]),
            ("ke_13_ke_13u", vec!["g_segen"]),
            ("ma_13_13_ed", vec!["g_amor"]),
            ("re_13_13_ed", vec!["g_ru"]),
        ] {
            let (shown, left) = play(&out, label, &[]);
            assert_eq!(shown, play(&fabula().exec, label, &[]).0, "{label}");
            assert_eq!(left, flags, "{label}");
        }
        let (_, left) = play(&out, "re_13_13_ed", &["g_re_13_2"]);
        assert_eq!(left, ["g_amanti", "g_re_13_2", "g_ru"]);
    }

    #[test]
    fn a_picked_route_decides_each_branch_behind_its_lock() {
        let out = spliced();
        for site in &ROUTE_SITES {
            let own = play(&fabula().exec, site.label, &[]).0;
            for route in 0..=REA {
                let target = site.picks.iter().find(|(value, _)| *value == route);
                let shown = play_with(&out, site.label, &[("route", route)]).0;
                if let Some((_, target)) = target {
                    let there = play(&out, target, &[]).0;
                    assert_eq!(shown[shown.len() - there.len()..], there, "{}", site.label);
                    assert!(!shown.contains(&"its own branch".to_owned()));
                } else {
                    assert_eq!(shown, own, "{} with route {route}", site.label);
                }
                let locked = play_with(&out, site.label, &[("route", route), ("malie", 1)]).0;
                assert_eq!(locked.last().unwrap(), "locked");
            }
        }
    }

    #[test]
    fn the_switch_plays_each_scenes_all_ages_way_and_both_ways_meet_again() {
        let out = spliced();
        for cut in &CUTS {
            let start = cut_start(cut);
            let (adult, _) = play(&out, &start, &[]);
            assert_eq!(adult, ["its 18+ way", "both ways"], "{start}");
            let (all_ages, _) = play(&out, &start, &[ALL_AGES]);
            let instead = cut.instead.iter().map(|_| "its all-ages way");
            let expected: Vec<&str> = instead.chain(["both ways"]).collect();
            assert_eq!(all_ages, expected, "{start}");
        }
    }

    #[test]
    fn an_all_ages_page_belongs_to_the_18_plus_label_it_stands_in() {
        let out = spliced();
        let named = |cut: &&Cut| {
            let test = out.code[cut.at as usize + 1..][..4].try_into().unwrap();
            let target = u32::from_le_bytes(test) + 5 + 1;
            let version = out.code[target as usize + 1..][..4].try_into().unwrap();
            let page = u32::from_le_bytes(version);
            let last = out.labels.iter().filter(|label| label.offset <= page);
            last.max_by_key(|label| label.offset).unwrap().name == cut.label
        };
        assert!(
            CUTS.iter()
                .filter(|cut| cut.instead.is_some())
                .all(|cut| named(&cut))
        );
    }

    #[test]
    fn a_script_with_another_seam_is_refused() {
        let mut other = fabula().exec;
        other.code[TAIL_HOOK as usize + 1] ^= 1;
        assert!(splice(other, &amantes().exec).is_err());
    }
}
