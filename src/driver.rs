use std::path::PathBuf;

use anyhow::bail;

use crate::Symbol;
use crate::backend::CodegenBackend;
use crate::backend::{assemble_and_link, x86};
use crate::borrowck::{BorrowChecker, NonLexicalChecker};
use crate::ctxt::GlobalCtxt;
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
        globals::create_session_globals_then(|| {
            Driver::compile(options).map_err(|error| anyhow::anyhow!("{error:#}"))
        })
    }

    /// The main compilation pipeline of the compiler, lexing, parsing, semantic checking, type
    /// checking, munching, optimizations, and lowering are all done here.
    fn compile(options: CompilerOptions) -> anyhow::Result<()> {
        // Generate the global context for the compileur
        let ctxt = GlobalCtxt::new(options)?;
        let kcx = ctxt.kcx();

        // Generate the parser
        let parser = BXParser::new();

        // Accumulate compilation unit programs
        let mut programs: Vec<Program> = Vec::new();

        // Generate the SourceMap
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

            let ir = MM::munch(kcx, program);

            BorrowChecker::<NonLexicalChecker>::check(&ir);

            kirie.extend(ir);
        }

        Optimizer::optimize(&mut kirie);

        let asm = x86::Asm::lower(kirie)?;

        let options = kcx.options();
        if let Some(asm_path) = &options.asm_path {
            std::fs::write(asm_path, asm)?;
            assemble_and_link(asm_path, &options.out_path)?;
        } else {
            std::fs::write(&options.out_path, asm)?;
        }

        Ok(())
    }
}
