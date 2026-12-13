use thin_vec::ThinVec;

use crate::frontend::ast::{BinOp, UnOp};
use crate::frontend::ast::{Block, Declaration, Ident, ProcDecl};
use crate::frontend::ast::{Expression, ExpressionKind};
use crate::frontend::ast::{Statement, StatementKind};
use crate::span::Span;
use crate::types::Ty;

/// The parsing context that is passed on to the parser.
pub(crate) struct ParseCtxt {
    offset: u32,
    // next_expr: Cell<usize>,
}

impl ParseCtxt {
    /// Constructs a new ParseCtxt, with an offset.
    pub const fn new(offset: u32) -> Self {
        Self { offset }
    }

    /// Converts a file-local byte offset into a global SourceMap byte offset by adding the file’s base offset.
    pub fn position(&self, local: usize) -> u32 {
        let local = u32::try_from(local).expect("source position exceeds u32 range");
        self.offset
            .checked_add(local)
            .expect("source position exceeds u32 address space")
    }

    /// Constructs a Span.
    pub fn span(&self, start: usize, end: usize) -> Span {
        Span::new(self.position(start), self.position(end))
    }

    pub fn expr(&self, kind: ExpressionKind, span: Span, ty: Option<Ty>) -> Box<Expression> {
        Box::new(Expression { kind, span, ty })
    }

    pub fn unary(&self, operator: UnOp, value: Box<Expression>, span: Span) -> Box<Expression> {
        self.expr(
            ExpressionKind::UnaryOperation { operator, value },
            span,
            None,
        )
    }

    pub fn binary(
        &self,
        operator: BinOp,
        lhs: Box<Expression>,
        rhs: Box<Expression>,
        span: Span,
    ) -> Box<Expression> {
        self.expr(
            ExpressionKind::BinaryOperation { lhs, operator, rhs },
            span,
            None,
        )
    }

    pub fn proc_decl(
        &self,
        proc_name: Ident,
        proc_args: Option<ThinVec<(Ident, Ty)>>,
        return_type: Option<Ty>,
        block: Box<Block>,
        span: Span,
    ) -> Declaration {
        Declaration::Proc(Box::new(ProcDecl {
            proc_name,
            proc_args,
            return_type,
            block,
            span,
        }))
    }

    pub fn statement(&self, kind: StatementKind, span: Span) -> Statement {
        Statement { kind, span }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::{BXParser, Lexer};
    use crate::globals::create_session_globals_then;

    #[test]
    fn identifiers_keep_their_own_token_spans() {
        create_session_globals_then(|| {
            let source = "def demo(x: int, y: int) { var a = (x), b = y : int; print(a); }";
            let ctx = ParseCtxt::new(100);
            let program = BXParser::new().parse(&ctx, Lexer::new(source)).unwrap();
            let Declaration::Proc(proc) = &program.0[0] else {
                panic!("expected a procedure");
            };
            let check = |ident: Ident, name: &str, start: u32| {
                assert_eq!(ident.name.as_str(), name);
                assert_eq!(ident.span, Span::new(start, start + name.len() as u32));
            };

            check(proc.proc_name, "demo", 104);
            let args = proc.proc_args.as_ref().unwrap();
            check(args[0].0, "x", 109);
            check(args[1].0, "y", 117);

            let StatementKind::Variable(var) = &proc.block.statements[0].kind else {
                panic!("expected a variable declaration");
            };
            check(var.names[0], "a", 131);
            check(var.names[1], "b", 140);
            let ExpressionKind::Variable(x) = var.values[0].kind else {
                panic!("expected a variable reference");
            };
            assert_eq!(var.values[0].span, Span::new(135, 138));
            assert_eq!(x.name, args[0].0.name);
            check(x, "x", 136);

            let StatementKind::Eval(call) = &proc.block.statements[1].kind else {
                panic!("expected an expression statement");
            };
            let ExpressionKind::ProcCall { proc_name, .. } = call.kind else {
                panic!("expected a procedure call");
            };
            check(proc_name, "print", 153);
        });
    }
}
