use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, ensure};

pub mod llvm;
pub mod x86;

pub trait CodegenBackend {
    fn lower(kirie: crate::ir::kirie::Kirie) -> anyhow::Result<String>;
}

/// Assemble and link an x86-64 Linux executable with the BX runtime.
pub fn assemble_and_link(asm_path: &Path, output: &Path) -> anyhow::Result<()> {
    // Keep the temporary executable on the same filesystem for the final rename.
    let dir =
        std::path::absolute(output)?.with_file_name(format!(".kohnard-{}", std::process::id()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .with_context(|| format!("failed to create {}", dir.display()))?;

    let result = build_executable(asm_path, &dir).and_then(|()| {
        fs::rename(dir.join("program"), output)
            .with_context(|| format!("failed to write {}", output.display()))
    });
    let cleanup = fs::remove_dir_all(&dir);
    result?;
    cleanup?;
    Ok(())
}

fn build_executable(asm_path: &Path, dir: &Path) -> anyhow::Result<()> {
    fs::write(
        dir.join("bxruntime.o"),
        include_bytes!(env!("BXRUNTIME_OBJECT")),
    )?;

    let status = Command::new(option_env!("KOHNARD_AS").unwrap_or("as"))
        .current_dir(dir)
        .args(["--64", "-o", "program.o"])
        .arg(std::path::absolute(asm_path)?)
        .status()
        .context("failed to run assembler (as)")?;
    ensure!(status.success(), "assembler failed with {status}");

    let status = Command::new(option_env!("KOHNARD_LD").unwrap_or("ld"))
        .current_dir(dir)
        .args([
            "-o",
            "program",
            "--dynamic-linker",
            env!("BX_DYNAMIC_LINKER"),
        ])
        .args([env!("BX_CRT1"), env!("BX_CRTI")])
        .args(["program.o", "bxruntime.o", "-lc", env!("BX_CRTN")])
        .status()
        .context("failed to run linker (ld)")?;
    ensure!(status.success(), "linker failed with {status}");
    Ok(())
}
