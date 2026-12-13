use crate::diag::DiagCtxt;

/// The compilation context, currently WIP
///
/// Should probably contain:
/// - Diagnostic information,
/// - Type interners,
/// - Global variables,
/// - Function definitions.
///
/// The working model in my head was as such:
/// Every file is a compilation unit. This makes sense, since each file provides a clean physical
/// abstraction from one another, by the virtue of being seperate things. Each file must also
/// define its used variables and functions, and if they are from some place else, at least mention
/// them somehow. So, even if we had multiple files in the pipeline, each thread would work on one
/// file at a time.
///
/// So, the compilation context (which is excessively needed as the number of things increase),
/// would indeed be per file (i.e. per compilation unit). Each file has its own type interner and
/// arena, its own diagnostic context (which actually thinking *can* be global, since the Span
/// information encodes globally in which file it was in), and the global variables and function
/// definitions which would be useful for the analyses that happen.
///
/// This is more prominent when you think about adding Structs, which all would live (I guess) in
/// their arena as well. And in my opinion it is not practical that much to share this context
/// across different threads.
///
/// TLDR: I am not sure how to structure this, with time it will be more natural.
pub struct GlobalCtxt {
    diag: DiagCtxt,
}

impl GlobalCtxt {
    pub const fn new() -> Self {
        Self {
            diag: DiagCtxt::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct KohnCtxt<'kcx> {
    gcx: &'kcx GlobalCtxt,
}

impl<'kcx> std::ops::Deref for KohnCtxt<'kcx> {
    type Target = &'kcx GlobalCtxt;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.gcx
    }
}
