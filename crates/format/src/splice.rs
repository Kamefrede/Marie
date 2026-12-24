//! The Amantes amentes scenes the 18+ script lacks, spliced into it (`research/splice.md`): the five extra stories, the
//! `re_13_2` branch behind the flag `g_hint`, the tail of `re_13_13_e2`, and the stores of the flags that unlock them.
//!
//! It lives here because it turns one [`Exec`] into another and reads no file; `install` calls it for the Vita's
//! `game.dat` and for the desktop.
//!
//! Everything new follows the end of its section, so no offset, index or address of the 18+ script moves. The only
//! edits in place are jumps out to a stub. With no flag set, an 18+ label therefore plays as before, the closing
//! seconds of `re_13_13_e2` apart.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::exec::{Exec, Label, Variable};

const JMP: u8 = 0x00;
const JNZ: u8 = 0x01;
const JZ: u8 = 0x02;
const CALL_ID_32: u8 = 0x03;
const CALL_ID_8: u8 = 0x04;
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

/// Flags the Amantes amentes script stores 1 in at the head of a label, some only while another flag is set.
const FLAG_STORES: [(&str, &[(&str, Option<&str>)]); 6] = [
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

    /// Declares an Amantes amentes flag after the 18+ script's variables, unless it has one of that name.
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

    /// Copies the Amantes amentes code in `range` to the end of the 18+ code, relocated, with its named labels, and
    /// returns where it starts. Relocated operands take the widest encoding, so none can overflow.
    fn copy(&mut self, range: Range<u32>) -> Result<u32, String> {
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

        let start = len_u32(&self.out.code)?;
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
    fn store_flags(&mut self, name: &str, stores: &[(&str, Option<&str>)]) -> Result<(), String> {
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
}
