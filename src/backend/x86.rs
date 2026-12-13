// The following code is absolutely garbage for the time being.
// And update is direly needed. What are those CompactStrings everywhere ??
// Should probably intern all the x86 assembly grammar, and just emit the slices

use compact_str::CompactString;

use crate::ir::kirie::*;

use super::CodegenBackend;

pub struct Asm {
    asm: Vec<CompactString>,
    params: Vec<LocalId>,
    next_label: u64,
    label_offset: u64,
}

impl CodegenBackend for Asm {
    fn lower(kirie: Kirie) -> anyhow::Result<String> {
        let mut asm = Asm::new();
        asm.lower_kirie(kirie);
        asm.emit(".section .note.GNU-stack,\"\",@progbits");

        let mut asmuk = asm.asm.join("\n");
        asmuk.push('\n');
        Ok(asmuk)
    }
}

impl Asm {
    fn new() -> Self {
        Self {
            asm: Vec::new(),
            params: Vec::new(),
            next_label: 0,
            label_offset: 0,
        }
    }

    fn lower_kirie(&mut self, kirie: Kirie) {
        for decl in kirie.0 {
            match decl.kind {
                DeclKind::Const(_) => {}
                DeclKind::Fn(fn_decl) => self.lower_fn_decl(fn_decl),
            }
        }
    }

    fn lower_fn_decl(&mut self, proc: FnDecl) {
        // reset per-proc state
        self.params.clear();
        self.label_offset = self.next_label;

        // Use a fresh buffer for this proc's body so nothing else gets captured.
        let mut body_buf: Vec<CompactString> = Vec::new();

        // helper closures to emit into body_buf
        let emit_body = |s: &str, buf: &mut Vec<CompactString>| {
            buf.push(CompactString::from(s));
        };

        // Copy incoming arguments directly into their local slots.
        let param_regs = ["%rdi", "%rsi", "%rdx", "%rcx", "%r8", "%r9"];

        for i in 0..proc.arg_count as usize {
            let arg = LocalId::new(i as u32 + 1);
            let source = if let Some(reg) = param_regs.get(i) {
                reg.to_string()
            } else {
                format!("{}(%rbp)", 8 * (i - 6 + 2))
            };
            emit_body(&format!("\tmovq\t{}, %r11", source), &mut body_buf);
            emit_body(
                &format!("\tmovq\t%r11, {}", self.local_for(arg)),
                &mut body_buf,
            );
        }

        // Temporarily redirect emits: we need lower_inst to write into body_buf.
        // To avoid changing lower_inst signature, collect lowered lines by calling helpers here:
        // Re-implement lowering loop locally using lower_inst-like logic but emitting into body_buf.
        // Simpler: swap self.asm with body_buf so existing lower_inst emits go into body_buf.
        let prev_asm = std::mem::take(&mut self.asm);
        self.asm = body_buf;
        // lower body instructions (this will push into self.asm which is the body_buf)
        for instr in proc.instructions.serialize() {
            self.lower_inst(instr);
        }
        // take the produced body
        body_buf = std::mem::take(&mut self.asm);
        // restore previous asm buffer (append prologue+body to it)
        self.asm = prev_asm;

        // One fixed stack slot per local declaration.
        let mut nvars = proc.locals.len();
        if nvars % 2 == 1 {
            nvars += 1;
        }

        // build prologue + body and append to global asm
        self.asm.push(CompactString::from(".text"));
        self.asm
            .push(CompactString::from(format!(".globl {}", proc.name)));
        self.asm
            .push(CompactString::from(format!("{}:", proc.name)));
        self.asm.push(CompactString::from("\tpushq\t%rbp"));
        self.asm.push(CompactString::from("\tmovq\t%rsp, %rbp"));
        self.asm
            .push(CompactString::from(format!("\tsubq\t${}, %rsp", 8 * nvars)));
        self.asm.extend(body_buf);
    }

    fn lower_inst(&mut self, instr: Inst) {
        match instr.kind {
            InstKind::Const {
                destination,
                constant,
            } => {
                let dst = self.local_for(destination);
                // A memory destination only accepts a sign-extended 32-bit immediate.
                if i32::try_from(constant).is_ok() {
                    self.emit(format!("\tmovq\t${constant}, {dst}"));
                } else {
                    self.emit(format!("\tmovabsq\t${constant}, %r11"));
                    self.emit(format!("\tmovq\t%r11, {dst}"));
                }
            }

            InstKind::Copi {
                destination,
                source,
            } => {
                let dst = self.local_for(destination);
                let src = self.local_for(source);
                self.emit(format!("\tmovq\t{}, %r11", src));
                self.emit(format!("\tmovq\t%r11, {}", dst));
            }

            InstKind::Borrow {
                destination,
                source,
                ..
            } => {
                let dst = self.local_for(destination);
                let src = self.place_for(source);
                self.emit(format!("\tleaq\t{}, %r11", src));
                self.emit(format!("\tmovq\t%r11, {}", dst));
            }

            InstKind::Load {
                destination,
                source,
            } => {
                let dst = self.local_for(destination);
                let src = self.place_for(source);
                self.emit(format!("\tmovq\t{}, %r11", src));
                self.emit(format!("\tmovq\t%r11, {}", dst));
            }

            InstKind::Store {
                destination,
                source,
            } => {
                let src = self.local_for(source);
                let dst = self.place_for(destination);
                self.emit(format!("\tmovq\t{}, %r11", src));
                self.emit(format!("\tmovq\t%r11, {}", dst));
            }

            // All local storage is already reserved in the function's frame.
            InstKind::StorageLive(_) | InstKind::StorageDead(_) => {}

            InstKind::LabelDecl(lbl) => {
                let label = self.format_label(&lbl);
                self.emit(format!("{}:", label));
            }

            InstKind::UnconditionalJump(lbl) => {
                let label = self.format_label(&lbl);
                self.emit(format!("\tjmp\t{}", label));
            }

            InstKind::ConditionalJump {
                opcode,
                condition,
                destination,
            } => {
                let cond = self.local_for(condition);
                self.emit(format!("\tcmpq\t$0, {}", cond));
                let j = match opcode {
                    JumpOpcode::JZ => "jz",
                    JumpOpcode::JNZ => "jnz",
                    JumpOpcode::JL => "jl",
                    JumpOpcode::JNL => "jge",
                    JumpOpcode::JLE => "jle",
                    JumpOpcode::JNLE => "jg",
                };
                let label = self.format_label(&destination);
                self.emit(format!("\t{}\t{}", j, label));
            }

            InstKind::UnaryOperation {
                opcode,
                operand,
                result,
            } => {
                let opnd = self.local_for(operand);
                let dst = self.local_for(result);
                match opcode {
                    UnOp::NEG => {
                        self.emit(format!("\tmovq\t{}, %r11", opnd));
                        self.emit("\tnegq\t%r11");
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    UnOp::NOT => {
                        self.emit(format!("\tmovq\t{}, %r11", opnd));
                        self.emit("\tnotq\t%r11");
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                }
            }

            InstKind::BinaryOperation {
                opcode,
                lhs,
                rhs,
                result,
            } => {
                let l = self.local_for(lhs);
                let r = self.local_for(rhs);
                let dst = self.local_for(result);
                match opcode {
                    BinOp::ADD => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\taddq\t{}, %r11", r));
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    BinOp::SUB => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\tsubq\t{}, %r11", r));
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    BinOp::MUL => {
                        self.emit(format!("\tmovq\t{}, %rax", l));
                        self.emit(format!("\timulq\t{}", r));
                        self.emit(format!("\tmovq\t%rax, {}", dst));
                    }
                    BinOp::DIV => {
                        self.emit(format!("\tmovq\t{}, %rax", l));
                        self.emit("\tcqto");
                        self.emit(format!("\tidivq\t{}", r));
                        self.emit(format!("\tmovq\t%rax, {}", dst));
                    }
                    BinOp::MOD => {
                        self.emit(format!("\tmovq\t{}, %rax", l));
                        self.emit("\tcqto");
                        self.emit(format!("\tidivq\t{}", r));
                        self.emit(format!("\tmovq\t%rdx, {}", dst));
                    }
                    BinOp::AND => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\tandq\t{}, %r11", r));
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    BinOp::OR => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\torq\t{}, %r11", r));
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    BinOp::XOR => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\txorq\t{}, %r11", r));
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    BinOp::SHL => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\tmovq\t{}, %rcx", r));
                        self.emit("\tsalq\t%cl, %r11");
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                    BinOp::SHR => {
                        self.emit(format!("\tmovq\t{}, %r11", l));
                        self.emit(format!("\tmovq\t{}, %rcx", r));
                        self.emit("\tsarq\t%cl, %r11");
                        self.emit(format!("\tmovq\t%r11, {}", dst));
                    }
                }
            }

            InstKind::Parameter {
                nth_param,
                source_temp,
            } => {
                assert!(self.params.len() + 1 == nth_param);
                self.params.push(source_temp);
            }

            InstKind::ProcCall {
                proc_name,
                arg_count,
                result,
            } => {
                let param_regs = ["%rdi", "%rsi", "%rdx", "%rcx", "%r8", "%r9"];
                assert!(arg_count == self.params.len());

                // first up to 6 into regs
                for (i, reg) in param_regs.into_iter().enumerate().take(self.params.len()) {
                    let a = self.params[i];
                    let src = self.local_for(a);
                    self.emit(format!("\tmovq\t{}, {}", src, reg));
                }

                let qarg = arg_count.saturating_sub(6);
                // Padding belongs before the arguments, so the first stack
                // argument stays immediately above the return address.
                if qarg & 0x1 == 1 {
                    self.emit("\tsubq\t$8, %rsp");
                }

                // rest pushed (reverse)
                if self.params.len() > 6 {
                    for idx in (6..self.params.len()).rev() {
                        let a = self.params[idx];
                        let src = self.local_for(a);
                        self.emit(format!("\tpushq\t{}", src));
                    }
                }

                self.emit(format!("\tcallq\t{}", proc_name));

                if qarg > 0 {
                    let restore = qarg + (qarg & 0x1);
                    self.emit(format!("\taddq\t${}, %rsp", restore * 8));
                }

                // Save the result in its local slot.
                let dst = self.local_for(result);
                self.emit(format!("\tmovq\t%rax, {}", dst));

                self.params.clear();
            }

            InstKind::Return(opt) => {
                if let Some(t) = opt {
                    let src = self.local_for(t);
                    self.emit(format!("\tmovq\t{}, %rax", src));
                } else {
                    // A void main must return success to the C runtime.
                    self.emit("\txorl\t%eax, %eax");
                }
                // emit an actual return here; TAC's shared epilogue (label + ret) will be emitted where present
                self.emit("\tmovq\t%rbp, %rsp");
                self.emit("\tpopq\t%rbp");
                self.emit("\tretq");
            }

            InstKind::Nop => {
                self.emit("nop");
            }
        }
    }

    fn local_for(&self, local: LocalId) -> String {
        self.format_temp_slot(usize::from(local))
    }

    /// Returns a memory operand. Dereferencing first loads the pointer value
    /// into a scratch register distinct from the load/store value register.
    fn place_for(&mut self, place: Place) -> String {
        match place {
            Place::Local(local) => self.local_for(local),
            Place::Deref(pointer) => {
                let pointer = self.local_for(pointer);
                self.emit(format!("\tmovq\t{}, %r10", pointer));
                "(%r10)".into()
            }
        }
    }

    fn format_temp_slot(&self, slot: usize) -> String {
        format!("-{}(%rbp)", 8 * (slot + 1))
    }

    fn format_label(&mut self, lbl: &Label) -> CompactString {
        let label = u64::from(lbl.0) + self.label_offset;
        self.next_label = self.next_label.max(label + 1);
        CompactString::from(format!(".L{label}"))
    }

    fn emit<S: AsRef<str>>(&mut self, a: S) {
        self.asm.push(CompactString::from(a.as_ref()));
    }
}

//
// #[cfg(test)]
// mod tests {
//     use super::*;
//     use crate::frontend::Symbol;
//     use crate::globals::create_session_globals_then;
//
//     #[test]
//     fn labels_and_branch_targets_are_unique_across_procedures() {
//         create_session_globals_then(|| {
//             let mut unit = CUTAC::new();
//             for name in ["first", "second", "third"] {
//                 unit.push(TACDeclaration::ProcDecl(ProcDecl::new(
//                     Symbol::intern(name),
//                     None,
//                     vec![
//                         TACInst::Const {
//                             destination: TACTemp::Temp(0),
//                             constant: 1,
//                         },
//                         TACInst::ConditionalJump {
//                             opcode: JumpOpcode::JNZ,
//                             condition: TACTemp::Temp(0),
//                             destination: Label(7),
//                         },
//                         TACInst::UnconditionalJump(Label(0)),
//                         TACInst::LabelDecl(Label(0)),
//                         TACInst::Return(None),
//                         TACInst::LabelDecl(Label(7)),
//                         TACInst::Return(None),
//                     ]
//                     .into(),
//                 )));
//             }
//
//             let assembly = Asm::lower(unit).unwrap();
//             let labels: Vec<_> = assembly
//                 .lines()
//                 .filter(|line| line.starts_with(".L"))
//                 .collect();
//             assert_eq!(labels, [".L0:", ".L7:", ".L8:", ".L15:", ".L16:", ".L23:"]);
//             for (fallthrough, taken) in [(0, 7), (8, 15), (16, 23)] {
//                 assert!(assembly.contains(&format!("\tjnz\t.L{taken}\n")));
//                 assert!(assembly.contains(&format!("\tjmp\t.L{fallthrough}\n")));
//             }
//         });
//     }
//
//     #[test]
//     fn maximum_local_label_does_not_overflow_between_procedures() {
//         create_session_globals_then(|| {
//             let mut unit = CUTAC::new();
//             for name in ["first", "second"] {
//                 unit.push(TACDeclaration::ProcDecl(ProcDecl::new(
//                     Symbol::intern(name),
//                     None,
//                     vec![
//                         TACInst::UnconditionalJump(Label(u32::MAX)),
//                         TACInst::LabelDecl(Label(u32::MAX)),
//                         TACInst::Return(None),
//                     ]
//                     .into(),
//                 )));
//             }
//
//             let assembly = Asm::lower(unit).unwrap();
//             assert!(assembly.contains("\tjmp\t.L4294967295\n.L4294967295:\n"));
//             assert!(assembly.contains("\tjmp\t.L8589934591\n.L8589934591:\n"));
//         });
//     }
// }
