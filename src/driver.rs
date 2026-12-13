use std::path::PathBuf;

use anyhow::bail;

use crate::Symbol;
use crate::backend::CodegenBackend;
use crate::backend::x86;
use crate::borrowck::{BorrowChecker, NonLexicalChecker};
use crate::ctxt::GlobalCtxt;
use crate::frontend::ast::Program;
use crate::frontend::parser::ParseCtxt;
use crate::frontend::{BXParser, Lexer, RetChecker, SemChecker, TypeChecker};
use crate::globals;
use crate::ir::MM;
use crate::opt::Optimizer;
use crate::options::CompilerOptions;
use crate::span::SourceMap;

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
        let ctxt = GlobalCtxt::new();
        let kcx = ctxt.kcx();

        // Generate the parser
        let parser = BXParser::new();

        // Accumulate compilation unit programs
        let mut cu_programs: Vec<(PathBuf, Program)> = Vec::new();

        // Generate the SourceMap
        let source_map = SourceMap::new(options.compilation_units)?;
        for file in source_map.files() {
            let cu_lexer = Lexer::new(&file.source);

            let parse_ctxt = ParseCtxt::new(file.offset);
            let cu_program = parser.parse(&parse_ctxt, cu_lexer)?;

            kcx.collect_globals(&cu_program)?;

            cu_programs.push((file.path.clone(), cu_program));
        }

        // Making sure a main function exists
        let main = Symbol::intern("main");
        let defs = kcx.defs();
        match defs.fn_sig(main) {
            Some(_) => {}
            None if defs.contains(main) => bail!("Cannot have main as global var, silly"),
            None => bail!("No main() ! Maybe I am a linker ?"),
        }

        for (cu, mut cu_program) in cu_programs.into_iter() {
            SemChecker::check(kcx, &cu_program)?;
            TypeChecker::check(kcx, &mut cu_program)?;
            RetChecker::check(&cu_program)?;

            let mut kirie = MM::munch(kcx, cu_program);
            println!("{}", kirie);

            BorrowChecker::<NonLexicalChecker>::check(&kirie);

            Optimizer::optimize(&mut kirie);

            let asm = x86::Asm::lower(kirie)?;

            let out_path = options.out_path.clone().unwrap_or_else(|| {
                let mut path = PathBuf::from(
                    cu.file_stem()
                        .and_then(|s| s.to_str())
                        .expect("file stem should be valid UTF-8"),
                );
                path.set_extension("s");
                path
            });

            std::fs::write(out_path, &asm)?;
        }

        Ok(())
    }
}
