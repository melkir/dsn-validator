//! Entry points for JavaScript, which fills `input`, calls a function, then
//! copies `output`. A negative length announces an error message.
use crate::{Change, Norm, Report, input::decode};
use anyhow::Result;
use serde::Serialize;
use std::cell::RefCell;

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// The report on the corrected file, and how it was corrected.
#[derive(Serialize)]
struct Fixed<'a> {
    #[serde(flatten)]
    report: &'a Report,
    /// One character per byte.
    output: String,
    changes: &'a [Change],
}

fn answer(run: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> isize {
    BUFFER.with_borrow_mut(|buffer| {
        let result = run(buffer);
        let sign = if result.is_ok() { 1 } else { -1 };
        *buffer = result.unwrap_or_else(|error| format!("{error:#}").into_bytes());
        sign * buffer.len().cast_signed()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn input(len: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| {
        buffer.resize(len, 0);
        buffer.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    BUFFER.with_borrow(Vec::as_ptr)
}

#[unsafe(no_mangle)]
pub extern "C" fn check(year: i32) -> isize {
    answer(|input| Ok(serde_json::to_vec(&Norm::of(input).check(input, year))?))
}

/// The input is a field. The answer has one description for each norm with this field.
#[unsafe(no_mangle)]
pub extern "C" fn describe() -> isize {
    answer(|input| Ok(serde_json::to_vec(&crate::describe(str::from_utf8(input)?))?))
}

#[unsafe(no_mangle)]
pub extern "C" fn fix(year: i32) -> isize {
    answer(|input| {
        let norm = Norm::of(input);
        let correction = norm.correct(input, norm.check(input, year), &[], year)?;
        Ok(serde_json::to_vec(&Fixed {
            report: &correction.after,
            output: decode(&correction.output),
            changes: &correction.changes,
        })?)
    })
}
