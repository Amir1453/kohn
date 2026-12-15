#![allow(dead_code, unused)]
//! Lexical borrow checking on the typed AST, before lowering to Kirie.

use hashbrown::HashMap;
use typed_index_collections::TiVec as IndexVec;

use crate::Symbol;
use crate::borrowck::{AccessKind, EnforceBorrow};
use crate::ctxt::KohnCtxt;
use crate::diag::Diag;
use crate::frontend::ast::{self, Expression, ExpressionKind, Ident, UnOp};
use crate::frontend::ast::{Statement, StatementKind};
use crate::ir::kirie::BorrowKind;
use crate::span::Span;
use crate::structs::BitSet;
use crate::types::Ty;

/// Lexical type checker, which is done before Kirie lowering.
/// Also, it is horrible to write.
pub struct LexicalTaxman;

impl EnforceBorrow for LexicalTaxman {
    type Input = ast::Program;

    /// Checks lexical lifetimes and shared-versus-mutable access rules.
    fn borrow_ck(kcx: KohnCtxt, program: &Self::Input) {
        for declaration in &program.0 {
            if let ast::Declaration::Proc(function) = declaration {
                FunctionChecker::new(kcx, function).check(function);
            }
        }
    }
}

crate::index::index_type!(BindingId);

/// Represents an unshadowed variable.
/// This is done by storing the scope depth as well.
struct Binding {
    ident: Option<Ident>,
    ty: Ty,
    depth: usize,
}

crate::index::index_type!(LoanId);

/// Represents a loan.
struct Loan {
    /// The Binding that is borrowed.
    borrowed: BindingId,
    /// The kind of loan, whether Mutable or Shared.
    kind: BorrowKind,
    /// Span of the loan.
    span: Span,
}

/// Represents the potentially active loans at a given point in the function's control flow.
#[derive(Clone, PartialEq, Eq)]
struct BorrowState {
    /// Loans retained until each reference binding's scope exits.
    holders: HashMap<BindingId, BitSet<LoanId>>,
    /// Loans created while evaluating the current expression or call.
    temporaries: BitSet<LoanId>,
}

impl BorrowState {
    /// Merges the loans from another borrow state into this one.
    fn union_with(&mut self, other: Self) {
        for (binding, loans) in other.holders {
            self.holders
                .entry(binding)
                .and_modify(|held| held.union_with(&loans))
                .or_insert(loans);
        }

        self.temporaries.union_with(&other.temporaries);
    }

    /// Joins two potentially reachable borrow states.
    fn join(destination: &mut Option<Self>, source: Option<Self>) {
        let Some(source) = source else { return };

        match destination {
            Some(state) => state.union_with(source),
            None => *destination = Some(source),
        }
    }
}

/// Separate exits keep a return, break, or continue from affecting later code.
#[derive(Default)]
struct Flow {
    /// State propagated to the following statement.
    next: Option<BorrowState>,
    /// State propagated outside the enclosing loop.
    breaks: Option<BorrowState>,
    /// State propagated back to the enclosing loop header.
    continues: Option<BorrowState>,
}

impl Flow {
    fn next(state: BorrowState) -> Self {
        Self {
            next: Some(state),
            ..Self::default()
        }
    }

    fn merge(&mut self, other: Self) {
        BorrowState::join(&mut self.next, other.next);
        BorrowState::join(&mut self.breaks, other.breaks);
        BorrowState::join(&mut self.continues, other.continues);
    }
}

struct FunctionChecker<'kcx> {
    kcx: KohnCtxt<'kcx>,

    /// Stack of lexical scopes, mapping variable names to their bindings.
    scopes: Vec<HashMap<Symbol, BindingId>>,

    /// Stores all bindings declared within the function.
    bindings: IndexVec<BindingId, Binding>,

    /// Maps declaration spans to binding IDs.
    binding_at: HashMap<Span, BindingId>,

    /// The indexed vector that stores the Loans.
    loans: IndexVec<LoanId, Loan>,

    /// Maps each Location to a Loan.
    loan_at: HashMap<Span, LoanId>,

    /// Total number of borrow expressions in the function, computed
    /// beforehand to allocate fixed-size loan bitsets.
    loan_count: usize,
}

impl<'kcx> FunctionChecker<'kcx> {
    /// Constructs a new FunctionChecker, which performs borrow checking on an individual AST
    /// function declaration.
    fn new(kcx: KohnCtxt<'kcx>, function: &ast::ProcDecl) -> Self {
        Self {
            kcx,
            scopes: vec![HashMap::new()],
            bindings: IndexVec::new(),
            binding_at: HashMap::new(),
            loans: IndexVec::new(),
            loan_at: HashMap::new(),
            loan_count: count_block(&function.block),
        }
    }

    /// Performs the lexical borrow checking.
    fn check(mut self, function: &ast::ProcDecl) {
        // Register function arguments in the top lexical scope
        for &(ident, ty) in function.proc_args.iter().flatten() {
            let binding = self.binding(Some(ident), ty.spanned, ident.span);
            self.scopes[0].insert(ident.name, binding);
        }

        // Start with an empty state.
        let state = BorrowState {
            holders: HashMap::new(),
            temporaries: self.empty_loans(),
        };

        // Parameters and declarations in the function body share a scope.
        self.check_statements(&function.block, state);
    }

    /// We need this and not directly check_block since the function arguments should be in the same
    /// scope as the locals, check_block would push a new scope which would invalidate referencing.
    fn check_statements(&mut self, block: &ast::Block, state: BorrowState) -> Flow {
        let mut flow = Flow::next(state);

        for statement in &block.statements {
            let Some(state) = flow.next.take() else { break };

            flow.merge(self.check_statement(statement, state));
        }

        flow
    }

    /// Basically check_statements, but pushes a new scope as well.
    fn check_block(&mut self, block: &ast::Block, state: BorrowState) -> Flow {
        self.scopes.push(HashMap::new());

        // Evaluate the statements in a new scope.
        let mut flow = self.check_statements(block, state);

        self.scopes.pop();

        // Remove the holders that were just blown off the scope.
        let depth = self.scopes.len();
        for state in [&mut flow.next, &mut flow.breaks, &mut flow.continues]
            .into_iter()
            .flatten()
        {
            // Retains only holders that have less depth than the current scope.
            state
                .holders
                .retain(|binding, _| self.bindings[*binding].depth < depth);
        }

        flow
    }

    fn check_statement(&mut self, statement: &Statement, mut state: BorrowState) -> Flow {
        match &statement.kind {
            StatementKind::Variable(variable) => {
                // Evaluate before introducing the name, so shadowing works.
                let loans = self.check_expression(&variable.value, &mut state);

                let binding = self.binding(
                    Some(variable.ident),
                    variable.ty.spanned,
                    variable.ident.span,
                );

                self.check_assign(binding, &loans, &mut state, variable.span);

                self.scopes
                    .last_mut()
                    .unwrap()
                    .insert(variable.ident.name, binding);
            }

            StatementKind::Assignment { target, value } => {
                let destination = match &target.kind {
                    ExpressionKind::Variable(ident) => self.lookup(ident.name),

                    ExpressionKind::UnaryOperation {
                        operator: UnOp::Deref,
                        value,
                    } => {
                        self.check_expression(value, &mut state);
                        None
                    }

                    _ => unreachable!(),
                };

                let loans = self.check_expression(value, &mut state);

                if let Some(binding) = destination {
                    self.check_access(binding, AccessKind::Write, &state, target.span);
                    self.check_assign(binding, &loans, &mut state, statement.span);
                }
            }

            StatementKind::Eval(expression) => {
                self.check_expression(expression, &mut state);
            }

            StatementKind::Return(expression) => {
                if let Some(expression) = expression {
                    self.check_expression(expression, &mut state);
                }
                return Flow::default();
            }

            StatementKind::Block(block) => return self.check_block(block, state),

            StatementKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                // Evaluate the condition first
                self.check_expression(condition, &mut state);

                // Release temporary loans created during condition evaluation.
                state.temporaries.clear();

                // Check the block.
                let mut flow = self.check_block(then_block, state.clone());

                // If there is an else_branch, evaluate and merge it.
                flow.merge(match else_branch {
                    Some(branch) => self.check_statement(branch, state),
                    None => Flow::next(state),
                });

                return flow;
            }

            StatementKind::While { condition, block } => {
                return self.check_while_loop(condition, block, state);
            }

            StatementKind::Jump(ast::JumpState::Break) => {
                return Flow {
                    breaks: Some(state),
                    ..Flow::default()
                };
            }

            StatementKind::Jump(ast::JumpState::Continue) => {
                return Flow {
                    continues: Some(state),
                    ..Flow::default()
                };
            }
        }

        state.temporaries.clear();
        Flow::next(state)
    }

    fn check_while_loop(
        &mut self,
        condition: &Expression,
        block: &ast::Block,
        mut header: BorrowState,
    ) -> Flow {
        let mut exits = None;

        // Performs fixed-point iteration
        loop {
            let previous = header.clone();
            let mut state = header.clone();

            // Check the condition
            self.check_expression(condition, &mut state);

            // Release temporary loans created during condition evaluation.
            state.temporaries.clear();

            if !matches!(condition.kind, ExpressionKind::Bool(true)) {
                BorrowState::join(&mut exits, Some(state.clone()));
            }

            let flow = self.check_block(block, state);
            BorrowState::join(&mut exits, flow.breaks);

            for back_edge in [flow.next, flow.continues].into_iter().flatten() {
                header.union_with(back_edge);
            }

            // If header does not change, we are done.
            if header == previous {
                return Flow {
                    next: exits,
                    ..Flow::default()
                };
            }
        }
    }

    /// Returns the loans carried by the value, and activates temporary borrows.
    fn check_expression(
        &mut self,
        expression: &Expression,
        state: &mut BorrowState,
    ) -> BitSet<LoanId> {
        match &expression.kind {
            ExpressionKind::Variable(ident) => {
                if let Some(binding) = self.lookup(ident.name) {
                    self.check_access(binding, AccessKind::Read, state, expression.span);

                    return state
                        .holders
                        .get(&binding)
                        .cloned()
                        .unwrap_or_else(|| self.empty_loans());
                }
            }

            ExpressionKind::UnaryOperation {
                operator: UnOp::Ref | UnOp::MutRef,
                value,
            } => {
                let borrowed = match &value.kind {
                    ExpressionKind::Variable(ident) => {
                        let Some(binding) = self.lookup(ident.name) else {
                            self.kcx.emit(
                                Diag::error("cannot borrow a global").with_span(expression.span),
                            );

                            return self.empty_loans();
                        };

                        binding
                    }

                    ExpressionKind::UnaryOperation {
                        operator: UnOp::Deref,
                        ..
                    } => {
                        self.kcx.emit(
                            Diag::error("sorry, no reborrows for now").with_span(expression.span),
                        );
                        return self.empty_loans();
                    }

                    _ => {
                        self.check_expression(value, state);
                        self.binding(None, value.get_type(), value.span)
                    }
                };

                if self.bindings[borrowed].ty.is_ref() {
                    self.kcx.emit(
                        Diag::error("sorry, no nested references for now")
                            .with_span(expression.span),
                    );
                    return self.empty_loans();
                }

                // Dont like this, TODO
                let kind = if matches!(
                    expression.kind,
                    ExpressionKind::UnaryOperation {
                        operator: UnOp::MutRef,
                        ..
                    }
                ) {
                    BorrowKind::Mutable
                } else {
                    BorrowKind::Shared
                };

                self.check_access(borrowed, AccessKind::Borrow(kind), state, expression.span);

                let loan = *self.loan_at.entry(expression.span).or_insert_with(|| {
                    self.loans.push_and_get_key(Loan {
                        borrowed,
                        kind,
                        span: expression.span,
                    })
                });

                state.temporaries.insert(loan);

                let mut result = self.empty_loans();
                result.insert(loan);
                return result;
            }

            ExpressionKind::UnaryOperation { value, .. } => {
                self.check_expression(value, state);
            }

            ExpressionKind::BinaryOperation { lhs, rhs, .. } => {
                self.check_expression(lhs, state);
                self.check_expression(rhs, state);
            }

            ExpressionKind::ProcCall { proc_args, .. } => {
                // Each nested call preserves the borrows of earlier arguments
                // to its enclosing call, then releases only its own temporaries.
                let saved = state.temporaries.clone();

                for argument in proc_args.iter().flatten() {
                    self.check_expression(argument, state);
                }

                state.temporaries = saved;
            }

            ExpressionKind::Number(_) | ExpressionKind::Bool(_) => {}
        }
        self.empty_loans()
    }

    /// An exclusive access conflicts with any loan, and a read with mutable loans.
    fn check_access(
        &self,
        binding: BindingId,
        access: AccessKind,
        state: &BorrowState,
        span: Span,
    ) {
        // Collect all currently active loans.
        let mut active = state.temporaries.clone();
        for loans in state.holders.values() {
            active.union_with(loans);
        }

        // Check for conflicts
        for loan_id in active.iter() {
            let loan = &self.loans[loan_id];

            if (loan.borrowed == binding)
                && (access.is_exclusive() || loan.kind == BorrowKind::Mutable)
            {
                let error = format!(
                    "cannot {} {} while a {} borrow is underway",
                    access.description(),
                    self.name(binding),
                    loan.kind.description()
                );
                self.kcx.emit(
                    Diag::error(error)
                        .with_span(span)
                        .with_label(loan.span, "original borrow is here"),
                );
            }
        }
    }

    /// Checks that the borrowed values outlive the destination
    /// binding and records the assigned loans in the borrow state.
    fn check_assign(
        &self,
        holder: BindingId,
        loans: &BitSet<LoanId>,
        state: &mut BorrowState,
        span: Span,
    ) {
        for id in loans.iter() {
            let borrowed = self.loans[id].borrowed;

            if self.bindings[borrowed].depth > self.bindings[holder].depth {
                let msg = format!(
                    "cannot store a reference to {} in {}, borrowed value has a shorter lexical scope",
                    self.name(borrowed),
                    self.name(holder)
                );
                self.kcx.emit(Diag::error(msg).with_span(span));
            }
        }

        state
            .holders
            .entry(holder)
            .and_modify(|held| held.union_with(loans))
            .or_insert_with(|| loans.clone());
    }

    fn name(&self, binding: BindingId) -> String {
        self.bindings[binding]
            .ident
            .map_or_else(|| "temp-kun".into(), |ident| format!("`{}`", ident.name))
    }

    fn empty_loans(&self) -> BitSet<LoanId> {
        BitSet::new(self.loan_count)
    }

    fn binding(&mut self, ident: Option<Ident>, ty: Ty, span: Span) -> BindingId {
        if ty.is_ptr()
            || ty
                .deref()
                .is_some_and(|inner| inner.is_ref() || inner.is_ptr())
        {
            self.kcx
                .emit(Diag::error("no nested references yet").with_span(span));
        }

        // Reuse declaration identities when visiting a loop body again.
        *self.binding_at.entry(span).or_insert_with(|| {
            self.bindings.push_and_get_key(Binding {
                ident,
                ty,
                depth: self.scopes.len() - 1,
            })
        })
    }

    fn lookup(&self, name: Symbol) -> Option<BindingId> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name).copied())
    }
}

/// Count borrow sites once so all typed bitsets have the same fixed domain.
/// We need this garbage because no good visitor trait, sad.
fn count_block(block: &ast::Block) -> usize {
    block.statements.iter().map(count_statement).sum()
}

/// Again, garbage code.
fn count_statement(statement: &Statement) -> usize {
    match &statement.kind {
        StatementKind::Variable(variable) => count_expression(&variable.value),

        StatementKind::Assignment { target, value } => {
            count_expression(target) + count_expression(value)
        }

        StatementKind::Eval(expression) => count_expression(expression),

        StatementKind::Return(expression) => expression.as_deref().map_or(0, count_expression),

        StatementKind::Block(block) => count_block(block),

        StatementKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            count_expression(condition)
                + count_block(then_block)
                + else_branch.as_deref().map_or(0, count_statement)
        }

        StatementKind::While { condition, block } => {
            count_expression(condition) + count_block(block)
        }

        StatementKind::Jump(_) => 0,
    }
}

/// Yet another garbage code.
fn count_expression(expression: &Expression) -> usize {
    match &expression.kind {
        ExpressionKind::UnaryOperation { operator, value } => {
            usize::from(matches!(operator, UnOp::Ref | UnOp::MutRef)) + count_expression(value)
        }

        ExpressionKind::BinaryOperation { lhs, rhs, .. } => {
            count_expression(lhs) + count_expression(rhs)
        }

        ExpressionKind::ProcCall { proc_args, .. } => proc_args
            .iter()
            .flatten()
            .map(|arg| count_expression(arg))
            .sum(),

        _ => 0,
    }
}
