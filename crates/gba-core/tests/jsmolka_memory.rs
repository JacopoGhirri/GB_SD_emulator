//! jsmolka `memory.gba` (MIT, pinned in docs/REFERENCES.md): memory mirrors (tests 1-8, from
//! `memory/mirrors.asm`) and 8-bit writes to video memory (tests 50-54, `memory/video_strb.asm`).
//!
//! Verdict (read from `memory.asm`): `m_exit` puts the failed test number in r12, 0 = all
//! passed, then `eval` and `idle: b idle`; same rule as `arm.gba` (see `common::check_jsmolka`).

mod common;

use common::check_jsmolka;

#[test]
fn gba_jsmolka_memory() {
    check_jsmolka("jsmolka/memory/memory.gba", 12);
}
