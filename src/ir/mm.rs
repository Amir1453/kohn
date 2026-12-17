use hashbrown::HashMap;
use thin_vec::ThinVec;
use typed_index_collections::TiVec as IndexVec;

use crate::Symbol;
use crate::ctxt::KohnCtxt;
use crate::frontend::ast::{self, *};
use crate::ir::BasicBlocks;
use crate::ir::kirie::{self, *};
use crate::span::Span;
use crate::structs::Stack;
use crate::types::Ty;

pub struct MM<'kcx> {
    /// GlobalCtxt handle.
    kcx: KohnCtxt<'kcx>,
    /// The IR we are building, that is Kirie.
    kirie: Kirie,
    /// The current functions instructions.
    proc_instructions: InstBlock,
    /// The LocalId -> LocalDecl storage.
    locals: IndexVec<LocalId, LocalDecl>,
    /// We start the label counter at 0, and it keeps growing for the current Kirie.
    /// However, each function instructions gets transformed into BB (CFG) form,
    /// where labels start from 0 regardless.
    label_counter: u32,
    // TODO vars and scope_locals should be combined
    /// Per scope user variables and compiler temps.
    vars: Stack<HashMap<Symbol, Place>>,
    /// Per scope locals. Used for Storage{Live/Dead} instructions.
    scope_locals: Stack<Vec<LocalId>>,
    /// When entering a loop, this stack allows for the management of break and continue.
    loop_stack: Stack<(Label, Label, usize)>,
}

impl<'kcx> MM<'kcx> {
    fn new(kcx: KohnCtxt<'kcx>) -> Self {
        Self {
            kcx,
            kirie: Kirie::new(),
            proc_instructions: InstBlock::new(),
            vars: Stack::new_with(HashMap::new()),
            scope_locals: Stack::new(),
            loop_stack: Stack::new(),
            locals: IndexVec::new(),
            label_counter: 0,
        }
    }

    /// Lowers a Typed Abstract Syntax Tree into Kirie.
    /// Kirie is the main IR form of Kohnard.
    pub fn munch(kcx: KohnCtxt<'kcx>, program: Program) -> Kirie {
        Self::new(kcx).munch_program(program)
    }

    fn munch_program(mut self, program: Program) -> Kirie {
        use InstKind::*;

        for decl in program.0 {
            match decl {
                ast::Declaration::Variable(var) => {
                    // We dont have globals anymore, only consts.
                    self.munch_const(*var);
                }

                ast::Declaration::Proc(proc) => {
                    // Disect the proc decl.
                    let crate::frontend::ast::ProcDecl {
                        proc_name,
                        proc_args,
                        return_type,
                        block,
                        span,
                    } = *proc;

                    // In Kirie, similar to rustc MIR, LocalId 0 maps to the return value.
                    let return_type = return_type.map(|ty| ty.spanned);
                    let ret_temp = self.fresh_local(return_type.unwrap_or(Ty::VOID), None);

                    // TODO Make this a scoped lambda.
                    // Push the new variable map for the function.
                    self.vars.push(HashMap::new());

                    // Get the argument count
                    let arg_count = proc_args.as_ref().map_or(0, |args| args.len() as u32);
                    // LocalIds 1 to arg_count map to the function arguments.
                    for (ident, ty) in proc_args.into_iter().flatten() {
                        let local = self.fresh_local(ty.spanned, Some(ident));
                        self.current_vars_insert(ident.name, Place::Local(local));
                    }

                    // Munch the function body.
                    self.munch_block(*block);

                    // Emit return function.
                    self.emit(Return(return_type.map(|_| ret_temp)));

                    // Get the instructions, and turn it into Basic Block form.
                    let instructions = std::mem::take(&mut self.proc_instructions);
                    let instructions = BasicBlocks::from_instrs(instructions);

                    // Get the function locals, create the function declaration.
                    let locals = std::mem::take(&mut self.locals);
                    let fn_decl =
                        kirie::FnDecl::new(proc_name.name, arg_count, locals, instructions);

                    // Push the function to Kirie.
                    self.kirie.push(kirie::Declaration {
                        kind: DeclKind::Fn(fn_decl),
                        span,
                    });

                    // Pop the variable map
                    self.vars.pop();
                }
            }
        }

        self.kirie
    }

    fn const_value(&self, name: Symbol) -> i64 {
        self.kcx
            .defs()
            .resolve(name)
            .and_then(|id| self.kcx.consts().get(id))
            .expect("checked global constant must have a value")
    }

    // TODO No need to actually store consts in Kirie.
    fn munch_const(&mut self, var: Variable) {
        let name = var.ident.name;
        let value = self.const_value(name);
        self.kirie.push(kirie::Declaration {
            kind: DeclKind::Const(ConstDecl::new(name, value)),
            span: var.span,
        });
    }

    /// Lowers a block of instructions.
    /// Blocks are scoped, so we enter a new scope when we munch one.
    fn munch_block(&mut self, block: Block) {
        // What I do is kinda dumb here, preferably vars and scope_locals should be stored in one
        // struct and pushed/popped together. However many iterations of code lead to this
        // fragmentation.

        // Push the vars and scope_locals.
        self.vars.push(HashMap::new());
        let depth = self.scope_locals.iter().len();
        self.scope_locals.push(Vec::new());

        // Lower each statement in the block.
        for stmt in block.statements {
            self.munch_statement(stmt);
        }

        // Since blocks are scoped, when going out of scope the locals die.
        // This is important for borrow checking.
        self.storage_dead(depth);

        // Pop the locals.
        self.scope_locals.pop();
        self.vars.pop();
    }

    fn munch_statement(&mut self, stmt: Statement) {
        use InstKind::*;

        match stmt.kind {
            StatementKind::Variable(variable) => {
                self.munch_variable(*variable);
            }

            StatementKind::Assignment { target, value } => {
                let destination = self.munch_place(*target, PlaceUse::Assignment);

                match destination {
                    Place::Local(local) => self.munch_expression_into(*value, local),
                    Place::Deref(_) => {
                        let source = self.munch_expression(*value);
                        self.emit(Store {
                            destination,
                            source,
                        });
                    }
                }
            }

            StatementKind::Block(block) => {
                self.munch_block(*block);
            }

            StatementKind::Eval(expression) => {
                self.munch_expression(*expression);
            }

            StatementKind::Return(expression) => match expression {
                Some(exp) => {
                    self.munch_expression_into(*exp, LocalId::RET);
                    self.storage_dead(0);
                    self.emit(Return(Some(LocalId::RET)));
                }
                None => {
                    self.storage_dead(0);
                    self.emit(Return(None));
                }
            },

            StatementKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                let tlabel = self.fresh_label();
                let flabel = self.fresh_label();
                let olabel = self.fresh_label();

                self.munch_boolean_expression(*condition, tlabel, flabel);
                self.emit_label(tlabel);

                self.munch_block(*then_block);
                self.emit(UnconditionalJump(olabel));

                self.emit_label(flabel);
                if let Some(elise) = else_branch {
                    self.munch_statement(*elise);
                }
                self.emit_label(olabel);
            }

            StatementKind::While { condition, block } => {
                let clabel = self.fresh_label();
                let blabel = self.fresh_label();
                let olabel = self.fresh_label();

                self.loop_stack
                    .push((clabel, olabel, self.scope_locals.iter().len()));

                self.emit_label(clabel);
                self.munch_boolean_expression(*condition, blabel, olabel);

                self.emit_label(blabel);
                self.munch_block(*block);

                self.emit(UnconditionalJump(clabel));

                self.emit_label(olabel);

                self.loop_stack.pop();
            }

            StatementKind::Jump(state) => match state {
                JumpState::Break => {
                    if let Some((_, brk, depth)) = self.loop_stack.top().copied() {
                        self.storage_dead(depth);
                        self.emit(UnconditionalJump(brk))
                    }
                }

                JumpState::Continue => {
                    if let Some((cont, _, depth)) = self.loop_stack.top().copied() {
                        self.storage_dead(depth);
                        self.emit(UnconditionalJump(cont))
                    }
                }
            },
        }
    }

    fn munch_variable(&mut self, var: Variable) {
        let local = self.fresh_local(var.ty.spanned, Some(var.ident));
        self.storage_live(local);
        self.munch_expression_into(*var.value, local);
        self.current_vars_insert(var.ident.name, Place::Local(local));
    }

    /// Return the storage denoted by an expression, without loading its value.
    fn munch_place(&mut self, expr: Expression, usage: PlaceUse) -> Place {
        let ty = expr.get_type();

        if let ExpressionKind::Variable(ident) = &expr.kind
            && let Some(place) = self.current_var_get(&ident.name)
        {
            return place;
        }

        match expr.kind {
            ExpressionKind::UnaryOperation {
                operator: ast::UnOp::Deref,
                value,
            } => match usage {
                PlaceUse::Borrow => self.munch_deref_place(*value),
                // Capture the pointer before the RHS can change it.
                PlaceUse::Assignment => Place::Deref(self.munch_expression(*value)),
            },

            kind => {
                // A borrowed rvalue needs its own addressable storage.
                let local = self.fresh_local(ty, None);
                self.storage_live(local);
                self.munch_expression_into(Expression { kind, ..expr }, local);
                Place::Local(local)
            }
        }
    }

    /// An immediate dereference can use the pointer's own local directly.
    fn munch_deref_place(&mut self, pointer: Expression) -> Place {
        if let ExpressionKind::Variable(ident) = &pointer.kind
            && let Some(Place::Local(local)) = self.current_var_get(&ident.name)
        {
            return Place::Deref(local);
        }

        Place::Deref(self.munch_expression(pointer))
    }

    fn munch_expression(&mut self, expr: Expression) -> LocalId {
        let destination = self.fresh_local(expr.get_type(), None);
        self.munch_expression_into(expr, destination);
        destination
    }

    fn munch_expression_into(&mut self, expr: Expression, destination: LocalId) {
        use InstKind::*;

        let ty = expr.get_type();

        if ty == Ty::BOOL {
            let tlabel = self.fresh_label();
            let flabel = self.fresh_label();
            let olabel = self.fresh_label();

            self.munch_boolean_expression(expr, tlabel, flabel);
            self.emit_label(tlabel);

            self.emit(Const {
                destination,
                constant: 1,
            });
            self.emit(UnconditionalJump(olabel));
            self.emit_label(flabel);
            self.emit(Const {
                destination,
                constant: 0,
            });
            self.emit_label(olabel);
        } else {
            match expr.kind {
                ExpressionKind::Variable(ident) => {
                    self.munch_variable_value(ident.name, destination)
                }

                ExpressionKind::Number(num) => {
                    self.emit(Const {
                        destination,
                        constant: num,
                    });
                }

                ExpressionKind::BinaryOperation { lhs, operator, rhs } => {
                    let ltmp = self.munch_expression(*lhs);
                    let rtmp = self.munch_expression(*rhs);

                    self.emit(BinaryOperation {
                        opcode: operator.into(),
                        lhs: ltmp,
                        rhs: rtmp,
                        result: destination,
                    });
                }

                ExpressionKind::UnaryOperation { operator, value } => match operator {
                    ast::UnOp::Ref => {
                        let source = self.munch_place(*value, PlaceUse::Borrow);
                        self.emit(Borrow {
                            kind: BorrowKind::Shared,
                            destination,
                            source,
                        });
                    }

                    ast::UnOp::MutRef => {
                        let source = self.munch_place(*value, PlaceUse::Borrow);
                        self.emit(Borrow {
                            kind: BorrowKind::Mutable,
                            destination,
                            source,
                        });
                    }

                    ast::UnOp::Deref => {
                        let source = self.munch_deref_place(*value);
                        self.emit(Load {
                            destination,
                            source,
                        });
                    }
                    _ => {
                        let utmp = self.munch_expression(*value);
                        self.emit(UnaryOperation {
                            opcode: operator.into(),
                            operand: utmp,
                            result: destination,
                        });
                    }
                },

                ExpressionKind::ProcCall {
                    proc_name,
                    proc_args,
                    ..
                } => {
                    let arg_count = proc_args.as_ref().map(|v| v.len()).unwrap_or(0);

                    let first_exp_type = proc_args
                        .as_ref()
                        .and_then(|args| args.first())
                        .map(|arg| arg.get_type())
                        .unwrap_or(Ty::ERROR);

                    // Finish nested calls before emitting this call's parameters.
                    let args: ThinVec<_> = proc_args
                        .into_iter()
                        .flatten()
                        .map(|arg| self.munch_expression(*arg))
                        .collect();

                    for (i, temp) in args.into_iter().enumerate() {
                        self.emit(Parameter {
                            nth_param: i + 1,
                            source_temp: temp,
                        });
                    }

                    // An Idea for polymorphism:
                    // instead of branching on each Ty:: value, we can build a mapping of Ty ->
                    // Speciialized function. So when doing a ProcCall, one would use proc_name:
                    // GenericFunctions::get_spec(proc_name: Symbol, ty: Ty) -> FnSig.
                    if proc_name.name.as_str() == "print" {
                        match first_exp_type {
                            Ty::INT => {
                                self.emit(ProcCall {
                                    proc_name: Symbol::intern("__print_int"),
                                    arg_count,
                                    result: destination,
                                });
                            }

                            Ty::BOOL => {
                                self.emit(ProcCall {
                                    proc_name: Symbol::intern("__print_bool"),
                                    arg_count,
                                    result: destination,
                                });
                            }
                            _ => {}
                        }
                    } else {
                        self.emit(ProcCall {
                            proc_name: proc_name.name,
                            arg_count,
                            result: destination,
                        });
                    }
                }

                _ => unreachable!(),
            }
        }
    }

    fn munch_boolean_expression(&mut self, expr: Expression, tlabel: Label, flabel: Label) {
        use InstKind::*;
        use JumpOpcode::*;

        match expr.kind {
            ExpressionKind::Variable(ident) => {
                let temp = self.fresh_local(Ty::BOOL, None);
                self.munch_variable_value(ident.name, temp);

                self.emit(ConditionalJump {
                    opcode: JZ,
                    condition: temp,
                    destination: flabel,
                });

                self.emit(UnconditionalJump(tlabel));
            }

            ExpressionKind::Bool(boo) => match boo {
                true => self.emit(UnconditionalJump(tlabel)),
                false => self.emit(UnconditionalJump(flabel)),
            },

            ExpressionKind::BinaryOperation {
                lhs, operator, rhs, ..
            } => {
                use ast::BinOp::*;
                use kirie::BinOp::SUB;

                match operator {
                    Equal | NEqual | L | LTE | G | GTE => {
                        let ltmp = self.munch_expression(*lhs);
                        let rtmp = self.munch_expression(*rhs);
                        let temp = self.fresh_local(Ty::INT, None);

                        self.emit(BinaryOperation {
                            opcode: SUB,
                            lhs: ltmp,
                            rhs: rtmp,
                            result: temp,
                        });

                        self.emit(ConditionalJump {
                            opcode: operator.into(),
                            condition: temp,
                            destination: tlabel,
                        });
                        self.emit(UnconditionalJump(flabel));
                    }

                    LAnd => {
                        let olabel = self.fresh_label();

                        self.munch_boolean_expression(*lhs, olabel, flabel);
                        self.emit_label(olabel);
                        self.munch_boolean_expression(*rhs, tlabel, flabel);
                    }

                    LOr => {
                        let olabel = self.fresh_label();
                        self.munch_boolean_expression(*lhs, tlabel, olabel);
                        self.emit_label(olabel);
                        self.munch_boolean_expression(*rhs, tlabel, flabel);
                    }

                    _ => {}
                }
            }

            ExpressionKind::UnaryOperation {
                operator, value, ..
            } => {
                use ast::UnOp::*;
                if let LNot = &operator {
                    self.munch_boolean_expression(*value, flabel, tlabel);
                } else if let Deref = &operator {
                    let source = self.munch_deref_place(*value);
                    let temp = self.fresh_local(Ty::BOOL, None);

                    self.emit(Load {
                        destination: temp,
                        source,
                    });

                    self.emit(ConditionalJump {
                        opcode: JZ,
                        condition: temp,
                        destination: flabel,
                    });

                    self.emit(UnconditionalJump(tlabel));
                }
            }

            ExpressionKind::ProcCall {
                proc_name,
                proc_args,
                ..
            } => {
                let arg_count = proc_args.as_ref().map(|v| v.len()).unwrap_or(0);

                let args: ThinVec<_> = proc_args
                    .into_iter()
                    .flatten()
                    .map(|arg| self.munch_expression(*arg))
                    .collect();
                for (i, temp) in args.into_iter().enumerate() {
                    self.emit(Parameter {
                        nth_param: i + 1,
                        source_temp: temp,
                    });
                }

                let result = self.fresh_local(Ty::BOOL, None);
                self.emit(ProcCall {
                    proc_name: proc_name.name,
                    arg_count,
                    result,
                });

                self.emit(ConditionalJump {
                    opcode: JZ,
                    condition: result,
                    destination: flabel,
                });
                self.emit(UnconditionalJump(tlabel));
            }

            _ => {}
        }
    }

    fn fresh_local(&mut self, ty: Ty, ident: Option<Ident>) -> LocalId {
        self.locals.push_and_get_key(LocalDecl { ty, ident })
    }

    fn storage_live(&mut self, local: LocalId) {
        self.scope_locals.top_mut().unwrap().push(local);
        self.emit(InstKind::StorageLive(local));
    }

    fn storage_dead(&mut self, depth: usize) {
        let locals: Vec<_> = self
            .scope_locals
            .iter()
            .skip(depth)
            .rev()
            .flat_map(|scope| scope.iter().rev().copied())
            .collect();

        for local in locals {
            self.emit(InstKind::StorageDead(local));
        }
    }

    fn fresh_label(&mut self) -> Label {
        let lbl = Label(self.label_counter);
        self.label_counter += 1;
        lbl
    }

    fn emit(&mut self, kind: InstKind) {
        self.proc_instructions.push(Inst {
            kind,
            span: Span::dummy_span(),
        });
    }

    fn emit_label(&mut self, label: Label) {
        self.emit(InstKind::LabelDecl(label));
    }

    // Stack helpers

    pub fn current_vars_insert(&mut self, name: Symbol, place: Place) {
        if let Some(current) = self.vars.top_mut() {
            current.insert(name, place);
        }
    }

    fn munch_variable_value(&mut self, name: Symbol, destination: LocalId) {
        let kind = match self.current_var_get(&name) {
            Some(source) => InstKind::Load {
                destination,
                source,
            },

            None => InstKind::Const {
                destination,
                constant: self.const_value(name),
            },
        };

        self.emit(kind);
    }

    pub fn current_var_get(&self, name: &Symbol) -> Option<Place> {
        for scope in self.vars.iter().rev() {
            if let Some(t) = scope.get(name) {
                return Some(*t);
            }
        }
        None
    }
}

enum PlaceUse {
    Borrow,
    Assignment,
}
