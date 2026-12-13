# Execution

Needs `binutils` to assemble and link. Or just use the flake.nix.

## Cargo

To build:
`cargo build`

To run:
`cargo run --release {filename}`

To test:
`cargo test`

## Nix

Use Nix with flakes enabled on `x86_64-linux`. You can get a development shell via nix:

```sh
nix develop
cargo run {filename}
gcc {filename} bxruntime.c
./a.out
```

You can also build and run via nix:

```sh
nix build
nix run . -- tests/examples/print42.bx -o print42.s
```

`nix flake check` runs the full test suite.

# Dependencies

- logos: Lexer
- lalrpop: Parser Generator
- compact_str: String with SSO
- petgraph: Graphs
- anyhow: Error handling
- thiserror: To generate error enums
- hashbrown: Hashing
- parking_lot: Fast Mutex
- scoped_tls: To have scoped TLS
- thin_vec: Word length Vector
- typed-index-collections: Provides IndexVec<I: Idx, T>
- smallvec: Inline storage Vector
- fixedbitset: Bit sets
