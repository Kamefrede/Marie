//! The Malie VM, opcode for opcode as `malie_fabula.exe`'s step function (`0x6843a0`, handler table `0x684ae0`) runs
//! them. The VM stack is byte addressed and grows down; values are 32-bit. Variables live in one byte-addressed memory
//! block. A native that has to wait returns a wait, and the VM yields it to the caller after that instruction.
//!
//! The PC pushes host pointers for `VM_DATA` constants and for `0x2B`/`0x30` addresses. Marie pushes the same values
//! offset into fixed ranges ([`DATA_BASE`], [`VAR_BASE`], [`STACK_BASE`]), so natives can tell them apart.

use std::fmt;

use format::exec::{Exec, Function};
use trace::{Event, Sink};

pub const DATA_BASE: u32 = 0x1000_0000;
pub const VAR_BASE: u32 = 0x2000_0000;
pub const STACK_BASE: u32 = 0x3000_0000;
const STACK_BYTES: u32 = 64 * 1024;
/// The return address a run starts with; returning to it ends the run.
const END: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The code ends inside an instruction, or IP left `VM_CODE`.
    CodeEnd {
        ip: u32,
    },
    /// An opcode the PC step function treats as invalid or as a debug dump.
    BadOpcode {
        ip: u32,
        opcode: u8,
    },
    /// A stack access fell outside the stack or off a 4-byte slot.
    Stack {
        ip: u32,
        address: u32,
    },
    /// A variable access fell outside variable memory.
    Memory {
        ip: u32,
        address: u32,
    },
    /// A call names an id the function table lacks, or `0x2D` names a native.
    BadFunction {
        ip: u32,
        id: u32,
    },
    DivideByZero {
        ip: u32,
    },
    UnknownLabel,
    /// A saved state's memory or stack size is not this script's.
    BadState,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

/// What a native returns: its value, which replaces the arguments on the stack, and a wait to yield, if any.
pub struct Outcome<W> {
    pub value: u32,
    pub wait: Option<W>,
}

pub trait Natives<S: Sink> {
    type Wait;

    /// `args[0]` is the argument pushed last, at the top of the VM stack, as the PC dispatcher receives them.
    fn call(&mut self, function: &Function, args: &[u32], sink: &mut S) -> Outcome<Self::Wait>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop<W> {
    Wait(W),
    /// The step budget ran out; call [`Vm::run`] again next frame.
    Budget,
    /// The run returned past its first frame, or hit opcode `0x05`.
    End,
}

/// Where a run stood: registers and stack, not variable memory. The engine keeps one at `main@title` and returns to
/// it when a scenario ends (`research/title-flow.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumePoint {
    stack: Vec<u32>,
    ip: u32,
    sp: u32,
    fp: u32,
}

/// Everything a save needs to continue the script: variable memory and the call stack with its registers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub memory: Vec<u8>,
    pub stack: Vec<u32>,
    pub ip: u32,
    pub sp: u32,
    pub fp: u32,
}

impl State {
    /// Where the script runs, then where each call it is in returns to, innermost first.
    pub fn call_ips(&self) -> impl Iterator<Item = u32> + '_ {
        call_ips(&self.stack, self.ip, self.fp)
    }
}

fn call_ips(stack: &[u32], ip: u32, fp: u32) -> impl Iterator<Item = u32> + '_ {
    let slot = move |address: u32| stack.get((address / 4) as usize).copied();
    let returns = core::iter::successors(Some(fp), move |&fp| slot(fp).filter(|&outer| outer > fp))
        .map_while(move |fp| slot(fp.checked_add(4)?))
        .take_while(|&ip| ip != END);
    core::iter::once(ip).chain(returns)
}

#[derive(Clone)]
pub struct Vm<'a> {
    exec: &'a Exec,
    /// Function-table positions by function id.
    by_id: Vec<Option<usize>>,
    /// Named label offsets, sorted, with the label's table position; function entries and `$L` jump targets excluded.
    anchors: Vec<(u32, usize)>,
    message_id: Option<u32>,
    memory: Vec<u8>,
    stack: Vec<u32>,
    ip: u32,
    sp: u32,
    fp: u32,
}

impl<'a> Vm<'a> {
    #[must_use]
    pub fn new(exec: &'a Exec) -> Self {
        let mut by_id = Vec::new();
        for (position, function) in exec.functions.iter().enumerate() {
            let id = function.id as usize;
            if by_id.len() <= id {
                by_id.resize(id + 1, None);
            }
            by_id[id] = Some(position);
        }
        let mut anchors: Vec<(u32, usize)> = exec
            .labels
            .iter()
            .enumerate()
            .filter(|(_, label)| {
                !label.name.starts_with('$') && exec.function(&label.name).is_none()
            })
            .map(|(position, label)| (label.offset, position))
            .collect();
        anchors.sort_unstable();
        Self {
            exec,
            by_id,
            anchors,
            message_id: exec.function("_ms_message").map(|function| function.id),
            memory: vec![0; exec.memory_size as usize],
            stack: vec![0; (STACK_BYTES / 4) as usize],
            ip: 0,
            sp: STACK_BYTES,
            fp: STACK_BYTES,
        }
    }

    /// Starts running at a label with an empty stack, as the engine does when it runs a label by name.
    ///
    /// # Errors
    /// When the script has no label of that name.
    pub fn start_label(&mut self, name: &str) -> Result<(), Error> {
        let label = self
            .exec
            .labels
            .iter()
            .find(|label| label.name == name)
            .ok_or(Error::UnknownLabel)?;
        self.ip = label.offset;
        self.sp = STACK_BYTES - 4;
        self.fp = STACK_BYTES;
        self.stack[(self.sp / 4) as usize] = END;
        Ok(())
    }

    #[must_use]
    pub fn resume_point(&self) -> ResumePoint {
        ResumePoint {
            stack: self.stack.clone(),
            ip: self.ip,
            sp: self.sp,
            fp: self.fp,
        }
    }

    /// Where the script runs.
    #[must_use]
    pub const fn ip(&self) -> u32 {
        self.ip
    }

    /// [`State::call_ips`] of the running script.
    pub fn call_ips(&self) -> impl Iterator<Item = u32> + '_ {
        call_ips(&self.stack, self.ip, self.fp)
    }

    #[must_use]
    pub fn state(&self) -> State {
        State {
            memory: self.memory.clone(),
            stack: self.stack.clone(),
            ip: self.ip,
            sp: self.sp,
            fp: self.fp,
        }
    }

    /// Continues from a saved state.
    ///
    /// # Errors
    /// When the state's memory or stack size is not this script's.
    pub fn restore(&mut self, state: &State) -> Result<(), Error> {
        if state.memory.len() != self.memory.len() || state.stack.len() != self.stack.len() {
            return Err(Error::BadState);
        }
        self.memory.clone_from(&state.memory);
        self.stack.clone_from(&state.stack);
        self.ip = state.ip;
        self.sp = state.sp;
        self.fp = state.fp;
        Ok(())
    }

    /// Continues from a resume point; variable memory keeps its current values.
    pub fn resume(&mut self, point: &ResumePoint) {
        self.stack.clone_from(&point.stack);
        self.ip = point.ip;
        self.sp = point.sp;
        self.fp = point.fp;
    }

    /// Replaces the value the native the VM waits after returned: the pick of a choice the player answers later.
    ///
    /// # Errors
    /// When the stack pointer lies outside the stack.
    pub fn set_result(&mut self, value: u32) -> Result<(), Error> {
        self.set_top(value)
    }

    /// Reads a variable's 32-bit value at a byte address.
    #[must_use]
    pub fn variable(&self, address: u32) -> Option<u32> {
        let at = address as usize;
        let bytes = self.memory.get(at..at + 4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The `len` bytes of variable memory from `address`.
    #[must_use]
    pub fn memory(&self, address: u32, len: u32) -> Option<&[u8]> {
        let at = address as usize;
        self.memory.get(at..at + len as usize)
    }

    /// Writes a variable's 32-bit value at a byte address, as a loaded save or global file would.
    ///
    /// # Errors
    /// When the address lies outside variable memory.
    pub fn set_variable(&mut self, address: u32, value: u32) -> Result<(), Error> {
        self.store(address, value)
    }

    /// Writes `bytes` into variable memory from `address`, as the global save's load does.
    ///
    /// # Errors
    /// When the bytes run past variable memory.
    pub fn set_memory(&mut self, address: u32, bytes: &[u8]) -> Result<(), Error> {
        let at = address as usize;
        let target = self
            .memory
            .get_mut(at..at + bytes.len())
            .ok_or(Error::Memory {
                ip: self.ip,
                address,
            })?;
        target.copy_from_slice(bytes);
        Ok(())
    }

    /// Runs until a native waits, the run ends, or `budget` instructions have run.
    ///
    /// # Errors
    /// On a malformed instruction or an access outside the stack or variable memory; the VM state is then undefined.
    pub fn run<S: Sink, N: Natives<S>>(
        &mut self,
        natives: &mut N,
        sink: &mut S,
        budget: u32,
    ) -> Result<Stop<N::Wait>, Error> {
        for _ in 0..budget {
            if self.ip == END {
                return Ok(Stop::End);
            }
            if let Ok(found) = self
                .anchors
                .binary_search_by_key(&self.ip, |&(offset, _)| offset)
            {
                let label = &self.exec.labels[self.anchors[found].1];
                sink.event(&Event::Label { name: &label.name });
            }
            if let Some(stop) = self.step(natives, sink)? {
                return Ok(stop);
            }
        }
        Ok(Stop::Budget)
    }

    #[allow(clippy::too_many_lines)]
    fn step<S: Sink, N: Natives<S>>(
        &mut self,
        natives: &mut N,
        sink: &mut S,
    ) -> Result<Option<Stop<N::Wait>>, Error> {
        let at = self.ip;
        let opcode = self.u8()?;
        match opcode {
            0x00 => self.ip = self.u32()?,
            0x01 | 0x02 => {
                let target = self.u32()?;
                let condition = self.pop()?;
                if (condition != 0) == (opcode == 0x01) {
                    self.ip = target;
                }
            }
            0x03 | 0x04 => {
                let id = if opcode == 0x03 {
                    self.u32()?
                } else {
                    u32::from(self.u8()?)
                };
                let count = u32::from(self.u8()?);
                let function = self.function(at, id)?;
                let first = self.slot_index(self.sp)?;
                let arguments =
                    self.stack
                        .get(first..first + count as usize)
                        .ok_or(Error::Stack {
                            ip: at,
                            address: self.sp,
                        })?;
                let outcome = natives.call(function, arguments, sink);
                self.sp = self.sp.wrapping_add(count * 4).wrapping_sub(4);
                self.set_slot(self.sp, outcome.value)?;
                if let Some(wait) = outcome.wait {
                    return Ok(Some(Stop::Wait(wait)));
                }
            }
            0x05 => return Ok(Some(Stop::End)),
            0x06 => {
                let address = self.top()?;
                let value = self.load(address)?;
                self.set_top(value)?;
            }
            0x07 => {
                let address = self.pop()?;
                let value = self.top()?;
                self.store(address, value)?;
            }
            // The PC reads 0x08 with the 0x0D handler; neither script reaches its one 0x08.
            0x08 | 0x0D => {
                let value = self.u32()?;
                self.push(value)?;
            }
            0x09 => {
                let offset = u32::from(self.u8()?);
                self.push(DATA_BASE + offset)?;
            }
            0x0A => {
                let offset = u32::from(self.u16()?);
                self.push(DATA_BASE + offset)?;
            }
            0x0C => {
                let offset = self.u32()?;
                self.push(DATA_BASE.wrapping_add(offset))?;
            }
            0x0E => {
                self.pop()?;
            }
            0x0F => self.push(0)?,
            0x11 => {
                let value = u32::from(self.u8()?);
                self.push(value)?;
            }
            0x12 => {
                let value = self.top()?;
                self.push(value)?;
            }
            0x13 => self.unary(u32::wrapping_neg)?,
            0x14 => self.binary(u32::wrapping_add)?,
            0x15 => self.binary(u32::wrapping_sub)?,
            0x16 => self.binary(u32::wrapping_mul)?,
            0x17 | 0x18 => {
                let divisor = self.pop()?.cast_signed();
                let dividend = self.top()?.cast_signed();
                if divisor == 0 {
                    return Err(Error::DivideByZero { ip: at });
                }
                let value = if opcode == 0x17 {
                    dividend.wrapping_div(divisor)
                } else {
                    dividend.wrapping_rem(divisor)
                };
                self.set_top(value.cast_unsigned())?;
            }
            0x19 => self.binary(|a, b| a & b)?,
            0x1A => self.binary(|a, b| a | b)?,
            0x1B => self.binary(|a, b| a ^ b)?,
            0x1C => self.unary(|a| !a)?,
            0x1D => self.unary(|a| u32::from(a != 0))?,
            0x1E => self.binary(|a, b| u32::from(a != 0 && b != 0))?,
            0x1F => self.binary(|a, b| u32::from(a != 0 || b != 0))?,
            0x20 => self.unary(|a| u32::from(a == 0))?,
            0x21 => self.binary(|a, b| u32::from(a.cast_signed() < b.cast_signed()))?,
            0x22 => self.binary(|a, b| u32::from(a.cast_signed() <= b.cast_signed()))?,
            0x23 => self.binary(|a, b| u32::from(a.cast_signed() > b.cast_signed()))?,
            0x24 => self.binary(|a, b| u32::from(a.cast_signed() >= b.cast_signed()))?,
            0x25 => self.binary(|a, b| u32::from(a == b))?,
            0x26 => self.binary(|a, b| u32::from(a != b))?,
            0x27 => self.binary(u32::wrapping_shl)?,
            0x28 => self.binary(|a, b| a.cast_signed().wrapping_shr(b).cast_unsigned())?,
            0x29 => self.unary(|a| a.wrapping_add(1))?,
            0x2A => self.unary(|a| a.wrapping_sub(1))?,
            0x2B => self.unary(|a| a.wrapping_add(VAR_BASE))?,
            0x2D => {
                let id = self.u32()?;
                let function = self.function(at, id)?;
                if function.is_native() {
                    return Err(Error::BadFunction { ip: at, id });
                }
                sink.event(&Event::Call {
                    name: &function.name,
                    start: None,
                });
                if Some(id) == self.message_id {
                    let index = self.top()?;
                    let text = self.exec.message_utf16(index).unwrap_or_default();
                    let bytes: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
                    sink.event(&Event::Msg {
                        index,
                        hash: trace::fnv1a64(&bytes),
                    });
                }
                let target = function.offset;
                self.push(self.ip)?;
                self.ip = target;
            }
            0x2E => {
                let offset = self.top()?;
                let value = self.slot(self.fp.wrapping_add(offset))?;
                self.set_top(value)?;
            }
            0x2F => {
                let offset = self.pop()?;
                let value = self.top()?;
                self.set_slot(self.fp.wrapping_add(offset), value)?;
            }
            0x30 => {
                let base = STACK_BASE.wrapping_add(self.fp);
                self.unary(|a| a.wrapping_add(base))?;
            }
            0x31 => {
                let locals = self.u32()?;
                self.push(self.fp)?;
                self.fp = self.sp;
                self.sp = self.sp.wrapping_sub(locals);
            }
            0x32 | 0x33 => {
                let operand = if opcode == 0x33 {
                    Some(self.u8()?)
                } else {
                    None
                };
                let value = self.top()?;
                let frame = self.fp;
                self.fp = self.slot(frame)?;
                self.ip = self.slot(frame.wrapping_add(4))?;
                // LEAVE_FUNC reads its argument byte count from the caller's code, just after the 0x2D call.
                let argument_bytes = match operand {
                    Some(bytes) => u32::from(bytes),
                    None if self.ip == END => 0,
                    None => u32::from(self.u8()?),
                };
                self.sp = frame.wrapping_add(4).wrapping_add(argument_bytes);
                self.set_slot(self.sp, value)?;
            }
            _ => return Err(Error::BadOpcode { ip: at, opcode }),
        }
        Ok(None)
    }

    fn function(&self, ip: u32, id: u32) -> Result<&'a Function, Error> {
        let exec = self.exec;
        self.by_id
            .get(id as usize)
            .copied()
            .flatten()
            .map(|position| &exec.functions[position])
            .ok_or(Error::BadFunction { ip, id })
    }

    fn code(&mut self, len: u32) -> Result<&[u8], Error> {
        let start = self.ip as usize;
        let bytes = self
            .exec
            .code
            .get(start..start + len as usize)
            .ok_or(Error::CodeEnd { ip: self.ip })?;
        self.ip += len;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.code(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let bytes = self.code(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let bytes = self.code(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    const fn slot_index(&self, address: u32) -> Result<usize, Error> {
        if address % 4 != 0 || address >= STACK_BYTES {
            return Err(Error::Stack {
                ip: self.ip,
                address,
            });
        }
        Ok((address / 4) as usize)
    }

    fn slot(&self, address: u32) -> Result<u32, Error> {
        Ok(self.stack[self.slot_index(address)?])
    }

    fn set_slot(&mut self, address: u32, value: u32) -> Result<(), Error> {
        let index = self.slot_index(address)?;
        self.stack[index] = value;
        Ok(())
    }

    fn push(&mut self, value: u32) -> Result<(), Error> {
        self.sp = self.sp.wrapping_sub(4);
        self.set_slot(self.sp, value)
    }

    fn pop(&mut self) -> Result<u32, Error> {
        let value = self.top()?;
        self.sp = self.sp.wrapping_add(4);
        Ok(value)
    }

    fn top(&self) -> Result<u32, Error> {
        self.slot(self.sp)
    }

    fn set_top(&mut self, value: u32) -> Result<(), Error> {
        self.set_slot(self.sp, value)
    }

    fn unary(&mut self, op: impl FnOnce(u32) -> u32) -> Result<(), Error> {
        let value = op(self.top()?);
        self.set_top(value)
    }

    /// `a op b`, where `b` is popped from the top and `a` below it is replaced.
    fn binary(&mut self, op: impl FnOnce(u32, u32) -> u32) -> Result<(), Error> {
        let b = self.pop()?;
        let a = self.top()?;
        self.set_top(op(a, b))
    }

    fn load(&self, address: u32) -> Result<u32, Error> {
        self.variable(address).ok_or(Error::Memory {
            ip: self.ip,
            address,
        })
    }

    fn store(&mut self, address: u32, value: u32) -> Result<(), Error> {
        let at = address as usize;
        let bytes = self.memory.get_mut(at..at + 4).ok_or(Error::Memory {
            ip: self.ip,
            address,
        })?;
        bytes.copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use format::exec::{Exec, Function, Label};
    use trace::{Event, Sink};

    use super::*;

    /// Function ids in the test script: 0 the native `nat`, 1 the native `wait`, 2 `_ms_message`, 3 a script function.
    fn exec(code: Vec<u8>, function_offset: u32) -> Exec {
        let function = |name: &str, id, offset| Function {
            name: name.into(),
            id,
            offset,
        };
        Exec {
            variables: Vec::new(),
            memory_size: 16,
            functions: vec![
                function("nat", 0, 0),
                function("wait", 1, 0),
                function("_ms_message", 2, function_offset),
                function("f", 3, function_offset),
            ],
            labels: vec![
                Label {
                    name: "start".into(),
                    offset: 0,
                },
                Label {
                    name: "f".into(),
                    offset: function_offset,
                },
            ],
            data: Vec::new(),
            code,
            message_index: std::iter::once(0..2).collect(),
            messages: vec![b'a', 0],
        }
    }

    #[derive(Default)]
    struct Log(Vec<String>);

    impl Sink for Log {
        fn event(&mut self, event: &Event<'_>) {
            self.0.push(format!("{event:?}"));
        }
    }

    /// `nat` returns the sum of its arguments and records them; `wait` returns 9 and yields.
    #[derive(Default)]
    struct Recorder(Vec<Vec<u32>>);

    impl Natives<Log> for Recorder {
        type Wait = ();

        fn call(&mut self, function: &Function, args: &[u32], _: &mut Log) -> Outcome<()> {
            self.0.push(args.to_vec());
            if function.name == "wait" {
                return Outcome {
                    value: 9,
                    wait: Some(()),
                };
            }
            Outcome {
                value: args.iter().sum(),
                wait: None,
            }
        }
    }

    /// Runs `code` from label `start` until it ends; returns the variable at address 0 and the native calls.
    fn run(code: Vec<u8>, function_offset: u32) -> (u32, Vec<Vec<u32>>, Vec<String>) {
        let exec = exec(code, function_offset);
        let mut vm = Vm::new(&exec);
        vm.start_label("start").unwrap();
        let mut natives = Recorder::default();
        let mut log = Log::default();
        loop {
            match vm.run(&mut natives, &mut log, 1000).unwrap() {
                Stop::End => break,
                Stop::Wait(()) => {}
                Stop::Budget => panic!("did not end"),
            }
        }
        (vm.variable(0).unwrap(), natives.0, log.0)
    }

    /// `push value; push 0; store; pop; stop`
    fn store_and_stop(mut code: Vec<u8>) -> Vec<u8> {
        code.extend([0x11, 0, 0x07, 0x0E, 0x05]);
        code
    }

    #[test]
    fn binary_operators_take_the_popped_value_as_right_operand() {
        let cases: [(u8, u8, u8, u32); 6] = [
            (0x15, 7, 3, 4),
            (0x17, 7, 2, 3),
            (0x18, 7, 4, 3),
            (0x21, 2, 3, 1),
            (0x23, 2, 3, 0),
            (0x27, 1, 4, 16),
        ];
        for (opcode, a, b, expected) in cases {
            let (value, _, _) = run(store_and_stop(vec![0x11, a, 0x11, b, opcode]), 0);
            assert_eq!(value, expected, "opcode {opcode:#x}");
        }
    }

    #[test]
    fn comparisons_and_division_are_signed() {
        let minus_one = (-1i32).to_le_bytes();
        let mut code = vec![0x0D];
        code.extend(minus_one);
        code.extend([0x11, 1, 0x21]);
        assert_eq!(run(store_and_stop(code), 0).0, 1);
        let mut code = vec![0x0D];
        code.extend((-7i32).to_le_bytes());
        code.extend([0x11, 2, 0x17]);
        assert_eq!(run(store_and_stop(code), 0).0, (-3i32).cast_unsigned());
    }

    #[test]
    fn resume_returns_to_the_point_and_keeps_variables() {
        // wait (yields); pop; push 0; load; inc; push 0; store; pop; end
        let code = vec![
            0x04, 1, 0, 0x0E, 0x11, 0, 0x06, 0x29, 0x11, 0, 0x07, 0x0E, 0x05,
        ];
        let exec = exec(code, 0);
        let mut vm = Vm::new(&exec);
        vm.start_label("start").unwrap();
        let mut natives = Recorder::default();
        let mut log = Log::default();
        assert_eq!(vm.run(&mut natives, &mut log, 1000), Ok(Stop::Wait(())));
        let point = vm.resume_point();
        assert_eq!(vm.run(&mut natives, &mut log, 1000), Ok(Stop::End));
        vm.resume(&point);
        assert_eq!(vm.run(&mut natives, &mut log, 1000), Ok(Stop::End));
        assert_eq!(vm.variable(0), Some(2));
        assert_eq!(natives.0.len(), 1, "the wait before the point runs once");
    }

    #[test]
    fn store_keeps_the_value_on_the_stack() {
        // push 5; push 0; store -> 5 stays; push 4; store it at 4; push 4; load; push 0; store; pop; stop
        let code = vec![
            0x11, 5, 0x11, 0, 0x07, 0x11, 4, 0x07, 0x0E, 0x11, 4, 0x06, 0x11, 1, 0x14,
        ];
        assert_eq!(run(store_and_stop(code), 0).0, 6);
    }

    #[test]
    fn jz_and_jnz_pop_their_condition() {
        // push 1; push 0; jz 11; push 2 -> the jump skips the push, so 1 is stored
        let code = vec![0x11, 1, 0x11, 0, 0x02, 11, 0, 0, 0, 0x11, 2];
        assert_eq!(run(store_and_stop(code), 0).0, 1);
        // push 1; push 1; jnz 11; push 2 -> the jump skips the push, so 1 is stored
        let code = vec![0x11, 1, 0x11, 1, 0x01, 11, 0, 0, 0, 0x11, 2];
        assert_eq!(run(store_and_stop(code), 0).0, 1);
    }

    #[test]
    fn natives_get_the_last_pushed_argument_first_and_their_result_replaces_the_arguments() {
        // push 7; push 1; push 2; callb nat 2 -> stack 7, 3; add -> 10
        let code = vec![0x11, 7, 0x11, 1, 0x11, 2, 0x04, 0, 2, 0x14];
        let (value, calls, _) = run(store_and_stop(code), 0);
        assert_eq!(calls, [vec![2, 1]]);
        assert_eq!(value, 10);
    }

    #[test]
    fn a_waiting_native_yields_after_its_result_is_pushed() {
        let code = vec![0x04, 1, 0];
        assert_eq!(run(store_and_stop(code), 0).0, 9);
    }

    #[test]
    fn script_calls_run_in_their_own_frame_and_return_one_value() {
        // push 7; push 40; call f; add, where f(a) = a + a local holding 1, and its result replaces its argument.
        // f: enter 4; push 1; push -4; store_fp; pop; push 8; load_fp; push -4; load_fp; add; ret 4
        let mut code = vec![0x11, 7, 0x11, 40, 0x2D, 3, 0, 0, 0, 0x14];
        code = store_and_stop(code);
        let function = u32::try_from(code.len()).unwrap();
        code.extend([0x31, 4, 0, 0, 0, 0x11, 1, 0x0D]);
        code.extend((-4i32).to_le_bytes());
        code.extend([0x2F, 0x0E, 0x11, 8, 0x2E, 0x0D]);
        code.extend((-4i32).to_le_bytes());
        code.extend([0x2E, 0x14, 0x33, 4]);
        let (value, _, log) = run(code, function);
        assert_eq!(value, 48);
        assert!(
            log.iter()
                .any(|event| event.contains("Call { name: \"f\", start: None }"))
        );
    }

    #[test]
    fn leave_func_reads_the_argument_byte_count_after_the_call() {
        // push 7; push 40; call f <4>; add -> 7 + 40
        let mut code = vec![0x11, 7, 0x11, 40, 0x2D, 3, 0, 0, 0, 4, 0x14];
        code = store_and_stop(code);
        let function = u32::try_from(code.len()).unwrap();
        code.extend([0x31, 0, 0, 0, 0, 0x11, 8, 0x2E, 0x32]);
        assert_eq!(run(code, function).0, 47);
    }

    #[test]
    fn message_calls_emit_a_msg_anchor_and_labels_emit_label_events() {
        // push 0; call _ms_message (returns 0 at once); pop; stop
        let mut code = vec![0x0F, 0x2D, 2, 0, 0, 0, 0x0E, 0x05];
        let function = u32::try_from(code.len()).unwrap();
        code.extend([0x31, 0, 0, 0, 0, 0x0F, 0x33, 4]);
        let exec = exec(code, function);
        let mut vm = Vm::new(&exec);
        vm.start_label("start").unwrap();
        let mut log = Log::default();
        assert_eq!(
            vm.run(&mut Recorder::default(), &mut log, 100).unwrap(),
            Stop::End
        );
        let hash = trace::fnv1a64(&[b'a', 0]);
        assert_eq!(
            log.0,
            [
                "Label { name: \"start\" }".to_owned(),
                "Call { name: \"_ms_message\", start: None }".to_owned(),
                format!("Msg {{ index: 0, hash: {hash} }}"),
            ]
        );
    }

    #[test]
    fn returning_from_the_first_frame_ends_the_run() {
        let code = vec![0x31, 0, 0, 0, 0, 0x0F, 0x33, 0];
        let exec = exec(code, 100);
        let mut vm = Vm::new(&exec);
        vm.start_label("start").unwrap();
        assert_eq!(
            vm.run(&mut Recorder::default(), &mut Log::default(), 100)
                .unwrap(),
            Stop::End
        );
    }
}
