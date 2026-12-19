//! The functions polars looks up in the library for a plugin function named
//! `parse`. pyo3-polars' `#[polars_expr]` would generate them, but its
//! `derive` feature pulls in polars-plan and with it polars-io,
//! polars-parquet and polars-ops; written out, they need only polars-ffi.

use super::{ParseKwargs, parse, parse_output};
use polars_arrow::ffi::{self, ArrowSchema};
use polars_core::prelude::*;
use polars_ffi::version_0::{CallerContext, SeriesExport, export_series, import_series_buffer};
use std::cell::RefCell;
use std::ffi::{CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

/// Keep `message` for `_polars_plugin_get_last_error_message`, which polars
/// calls when a plugin function leaves its return value empty.
fn set_last_error(message: impl std::fmt::Display) {
    let message = CString::new(message.to_string().replace('\0', "")).unwrap_or_default();
    LAST_ERROR.with(|last| *last.borrow_mut() = message);
}

/// Run `f`, turning an error or a panic into the last error message.
fn report<T>(f: impl FnOnce() -> PolarsResult<T>) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(value)) => Some(value),
        Ok(Err(err)) => {
            set_last_error(err);
            None
        }
        Err(_) => {
            set_last_error("scah.polars.parse panicked");
            None
        }
    }
}

/// # Safety
/// `ptr` points to `len` readable bytes.
unsafe fn read_kwargs(ptr: *const u8, len: usize) -> PolarsResult<ParseKwargs> {
    // SAFETY: the caller's contract.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    serde_pickle::from_slice(bytes, Default::default())
        .map_err(|err| polars_err!(InvalidOperation: "invalid scah.polars.parse arguments: {err}"))
}

/// The plugin ABI version this library implements.
#[unsafe(no_mangle)]
pub extern "C" fn _polars_plugin_get_version() -> u32 {
    let (major, minor) = polars_ffi::get_version();
    (u32::from(major) << 16) + u32::from(minor)
}

/// The message of the last error on this thread.
#[unsafe(no_mangle)]
pub extern "C" fn _polars_plugin_get_last_error_message() -> *const c_char {
    LAST_ERROR.with(|last| last.borrow().as_ptr())
}

/// The output field of `parse`.
///
/// # Safety
/// Polars passes `len` valid schemas at `fields`, a writable empty schema at
/// `return_value`, and `kwargs_len` bytes at `kwargs_ptr`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _polars_plugin_field_parse(
    fields: *mut ArrowSchema,
    len: usize,
    return_value: *mut ArrowSchema,
    kwargs_ptr: *const u8,
    kwargs_len: usize,
) {
    let field = report(|| {
        // SAFETY: the caller's contract.
        let inputs = unsafe { std::slice::from_raw_parts(fields, len) }
            .iter()
            // SAFETY: each schema is valid.
            .map(|field| unsafe { ffi::import_field_from_c(field) }.map(|f| Field::from(&f)))
            .collect::<PolarsResult<Vec<_>>>()?;
        // SAFETY: the caller's contract.
        let kwargs = unsafe { read_kwargs(kwargs_ptr, kwargs_len) }?;
        parse_output(&inputs, kwargs)
    });
    if let Some(field) = field {
        let schema = ffi::export_field_to_c(&field.to_arrow(CompatLevel::newest()));
        // SAFETY: `return_value` is writable and holds an empty schema.
        unsafe { *return_value = schema };
    }
}

/// Run `parse` on a chunk of the column.
///
/// # Safety
/// Polars passes `input_len` valid series at `inputs`, `kwargs_len` bytes at
/// `kwargs_ptr`, and a writable empty series at `return_value`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _polars_plugin_parse(
    inputs: *mut SeriesExport,
    input_len: usize,
    kwargs_ptr: *const u8,
    kwargs_len: usize,
    return_value: *mut SeriesExport,
    _context: *mut CallerContext,
) {
    let series = report(|| {
        // SAFETY: the caller's contract; this takes ownership of the inputs.
        let inputs = unsafe { import_series_buffer(inputs, input_len) }?;
        // SAFETY: the caller's contract.
        let kwargs = unsafe { read_kwargs(kwargs_ptr, kwargs_len) }?;
        parse(&inputs, kwargs)
    });
    if let Some(series) = series {
        // SAFETY: `return_value` is writable and holds an empty series.
        unsafe { *return_value = export_series(&series) };
    }
}
