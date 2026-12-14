use crate::span::SourceMap;

pub enum CompilationStatus {
    Continue,
    Abort,
}

pub struct DiagCtxt {
    diags: Vec<Diagnostic>,
}

impl DiagCtxt {
    pub const fn new() -> Self {
        Self { diags: Vec::new() }
    }

    pub fn emit(&mut self, error: impl Diagnosable) {
        self.diags.push(error.into_diagnostic());
    }

    pub fn has_errors(&self) -> bool {
        self.diags
            .iter()
            .any(|diag| matches!(diag.level, DiagLevel::Error))
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diags
    }
}

pub trait Diagnosable {
    fn into_diagnostic(self) -> Diagnostic;
}

pub struct Diagnostic {
    pub level: DiagLevel,
    pub message: String,
}

pub enum DiagLevel {
    Warning,
    Error,
}

pub struct Renderer<'a> {
    source_map: &'a SourceMap,
}

impl Renderer<'_> {
    pub fn render(
        &self,
        diagnostic: &Diagnostic,
        output: &mut impl std::fmt::Write,
    ) -> std::io::Result<()> {
        todo!()
    }
}
