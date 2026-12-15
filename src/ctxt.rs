use std::cell::{Ref, RefCell};

use crate::diag::DiagCtxt;
use crate::frontend::ast;
use crate::frontend::definitions::{Consts, DuplicateDefinition, GlobalDefs};
use crate::options::CompilerOptions;
use crate::span::SourceMap;
use crate::structs::FreezeLock;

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
///
/// Another problematic thing for example is [`GlobalDefs`]. It only needs to be constructed once,
/// after which it can be immutable, however that is not easy to show in a struct like this. We
/// could generate the defs outside, and then move them in to the ctxt, but then you would have to
/// do this for 10 other different structs, you could wrap them in RefCell, but then the access is
/// going to be annoying.
///
/// What rustc uses instead is FreezeLock, which until you freeze it, will give out RefCell
/// references, and after freezing it will instead use shared references. This type of logic is
/// useful in the case of defs, which only needs to be mutable up to some point I, after which it
/// can be immutable and we do not care.
pub struct GlobalCtxt {
    /// TODO In concurrent mode, RefCell cannot be used.
    dcx: RefCell<DiagCtxt>,
    defs: FreezeLock<GlobalDefs>,
    consts: FreezeLock<Consts>,
    source_map: SourceMap,
    options: CompilerOptions,
}

impl GlobalCtxt {
    #[inline(always)]
    pub fn new(options: CompilerOptions) -> anyhow::Result<Self> {
        Ok(Self {
            dcx: RefCell::new(DiagCtxt::new()),
            defs: FreezeLock::new(GlobalDefs::new()),
            consts: FreezeLock::new(Consts::new()),
            source_map: SourceMap::new(&options.compilation_units)?,
            options,
        })
    }

    /// Collect definitions and constant values before either table is frozen.
    pub fn collect_globals(&self, program: &ast::Program) -> Result<(), DuplicateDefinition> {
        let mut defs = self.defs.write();
        defs.walk_program(program)?;
        self.consts.write().walk_program(program, &defs);
        Ok(())
    }

    pub fn kcx(&self) -> KohnCtxt<'_> {
        KohnCtxt { gcx: self }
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

impl<'kcx> KohnCtxt<'kcx> {
    #[inline]
    pub fn diagnostics(self) -> Ref<'kcx, [crate::diag::Diag]> {
        Ref::map(self.gcx.dcx.borrow(), |dcx| dcx.diagnostics())
    }

    #[inline]
    pub fn has_errors(self) -> bool {
        self.dcx.borrow().has_errors()
    }

    #[inline]
    pub fn emit(self, diag: crate::diag::Diag) {
        self.dcx.borrow_mut().emit(diag);
    }

    #[inline]
    pub fn defs(self) -> &'kcx GlobalDefs {
        self.gcx.defs.freeze()
    }

    #[inline]
    pub fn consts(self) -> &'kcx Consts {
        self.gcx.consts.freeze()
    }

    #[inline]
    pub fn source_map(self) -> &'kcx SourceMap {
        &self.gcx.source_map
    }

    #[inline]
    pub fn options(self) -> &'kcx CompilerOptions {
        &self.gcx.options
    }
}
