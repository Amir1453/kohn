use std::path::PathBuf;

use anyhow::bail;

use crate::Symbol;
use crate::backend::CodegenBackend;
use crate::backend::x86;
use crate::borrowck::EnforceBorrow;
use crate::borrowck::LexicalTaxman;
use crate::borrowck::NonLexicalLifetimes;
use crate::ctxt::GlobalCtxt;
use crate::ctxt::KohnCtxt;
use crate::diag::Renderer;
use crate::frontend::ast::Program;
use crate::frontend::parser::ParseCtxt;
use crate::frontend::{BXParser, Lexer, RetChecker, SemChecker, TypeChecker};
use crate::globals;
use crate::ir;
use crate::ir::MM;
use crate::opt::Optimizer;
use crate::options::CompilerOptions;

pub struct Driver {}

impl Driver {
    /// The CLI entrypoint of the compiler, where the CompilerOptions are provided by shell
    /// arguments.
    pub fn cli() -> anyhow::Result<()> {
        let options = CompilerOptions::from_env()?;

        Self::entrypoint(options)
    }

    /// The testing entrypoint of the compiler, intended for use with integration tests.
    pub fn drive(cu: &PathBuf, out_path: &PathBuf) -> anyhow::Result<()> {
        let options = CompilerOptions::from_paths(cu, out_path);

        Self::entrypoint(options)
    }

    /// All entrances are done through here, where we create the session globals.
    /// An Error might contain a Symbol that is only meaningful when the session globals exist.
    /// This case must be handled.
    fn entrypoint(options: CompilerOptions) -> anyhow::Result<()> {
        // Generate the global context for the compileur
        let ctxt = GlobalCtxt::new(options)?;
        let kcx = ctxt.kcx();

        globals::create_session_globals_then(|| {
            let result = Self::compile(kcx);

            let renderer = Renderer::new(kcx.source_map());
            let mut diags = String::new();

            for diag in kcx.diagnostics().iter() {
                renderer.render(diag, &mut diags)?;
            }

            eprint!("{diags}");

            result.map_err(|err| anyhow::anyhow!("{err}"))
        })
    }

    /// The main compilation pipeline of the compiler, lexing, parsing, semantic checking, type
    /// checking, munching, optimizations, and lowering are all done here.
    ///
    /// This needs to be kept simple, as it has to be clear enough to understand.
    ///
    /// Returns anyhow::Result<
    fn compile(kcx: KohnCtxt<'_>) -> anyhow::Result<()> {
        // Generate the parser
        let parser = BXParser::new();

        // Accumulate compilation unit programs
        let mut programs: Vec<Program> = Vec::new();

        // Populate the globals across compilation units
        for file in kcx.source_map().files() {
            let cu_lexer = Lexer::new(&file.source);

            let parse_ctxt = ParseCtxt::new(file.offset);
            let program = parser.parse(&parse_ctxt, cu_lexer)?;

            kcx.collect_globals(&program)?;

            programs.push(program);
        }

        // Making sure a main function exists
        let main = Symbol::intern("main");
        let defs = kcx.defs();
        match defs.fn_sig(main) {
            Some(_) => {}
            None if defs.contains(main) => bail!("Cannot have main as global var, silly"),
            None => bail!("No main() ! Maybe I am a linker ?"),
        }

        let mut kirie = ir::Kirie::new();
        for mut program in programs.into_iter() {
            SemChecker::check(kcx, &program)?;
            TypeChecker::check(kcx, &mut program)?;
            RetChecker::check(&program)?;

            // LexicalTaxman::borrow_ck(kcx, &program);
            // if kcx.has_errors() {
            //     bail!("compilation failed due to previous errors");
            // }

            let ir = MM::munch(kcx, program);
            println!("{ir}");

            NonLexicalLifetimes::borrow_ck(kcx, &ir);

            kirie.extend(ir);
        }

        if kcx.has_errors() {
            bail!("compilation failed due to previous errors");
        }

        Optimizer::optimize(&mut kirie);

        let asm = x86::Asm::lower(kirie)?;

        std::fs::write(&kcx.options().out_path, &asm)?;

        Ok(())
    }
}
