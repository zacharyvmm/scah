use polars_arrow::array::Array;
use polars_core::prelude::PolarsResult;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, OnceLock};

/// The least HTML worth handing to another thread.
const MIN_BYTES_PER_RUN: usize = 1 << 20;

/// The most threads one call runs on: `POLARS_MAX_THREADS`, like polars'
/// own pool, or else one per core.
static MAX_THREADS: LazyLock<usize> = LazyLock::new(|| {
    std::env::var("POLARS_MAX_THREADS")
        .ok()
        .and_then(|threads| threads.parse().ok())
        .or_else(|| std::thread::available_parallelism().ok().map(Into::into))
        .unwrap_or(1usize)
        .max(1)
});

/// Calls of `parse` running now.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// A running call of `parse`, counted in [`RUNNING`] until dropped.
struct Running {
    /// No other call was running when this one started.
    alone: bool,
}

impl Running {
    fn enter() -> Self {
        let alone = RUNNING.fetch_add(1, Ordering::AcqRel) == 0;
        Self { alone }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Consecutive documents of the column, parsed into one output chunk.
#[derive(Clone, Copy)]
pub(super) struct Run<'a> {
    pub first_row: usize,
    pub documents: &'a [Option<&'a str>],
}

#[derive(Clone, Copy)]
enum Worker {
    /// The thread polars called the plugin on. It parses every run the
    /// helpers leave.
    Caller,
    /// A thread of the call's own. It stops taking runs once another call
    /// starts.
    Helper,
}

impl Worker {
    fn takes_runs(self) -> bool {
        match self {
            Self::Caller => true,
            Self::Helper => RUNNING.load(Ordering::Acquire) == 1,
        }
    }
}

/// Parse `documents` with `parse_run`, returning one chunk per run, in row
/// order.
///
/// Polars runs the plugin on one of its threads per call, and its
/// streaming engine runs many calls at once. A call that starts while no
/// other is running splits its documents into runs of about
/// `MIN_BYTES_PER_RUN` and shares them with helper threads, which stop
/// taking runs once another call starts, so concurrent calls don't
/// oversubscribe the cores.
pub(super) fn parse_in_runs<F>(
    documents: &[Option<&str>],
    parse_run: F,
) -> PolarsResult<Vec<Box<dyn Array>>>
where
    F: Fn(Run<'_>) -> PolarsResult<Box<dyn Array>> + Sync,
{
    let total: usize = documents
        .iter()
        .flatten()
        .map(|document| document.len())
        .sum();
    let running = Running::enter();
    let run_count = if running.alone {
        (total / MIN_BYTES_PER_RUN).clamp(1, *MAX_THREADS * 4)
    } else {
        1
    };
    let runs = split_by_bytes(documents, run_count, total);
    if runs.len() == 1 {
        return Ok(vec![parse_run(runs[0])?]);
    }

    let next = AtomicUsize::new(0);
    let results: Vec<OnceLock<PolarsResult<Box<dyn Array>>>> =
        runs.iter().map(|_| OnceLock::new()).collect();
    let work = |worker: Worker| {
        while worker.takes_runs() {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(&run) = runs.get(index) else { break };
            let _ = results[index].set(parse_run(run));
        }
    };
    // A panicking helper makes the scope panic, which `abi::report` catches.
    std::thread::scope(|scope| {
        for _ in 1..(*MAX_THREADS).min(runs.len()) {
            scope.spawn(|| work(Worker::Helper));
        }
        work(Worker::Caller);
    });
    results
        .into_iter()
        .map(|result| {
            result
                .into_inner()
                .expect("the caller runs what helpers leave")
        })
        .collect()
}

/// Split `documents` into at most `parts` runs of about the same number of
/// bytes.
fn split_by_bytes<'a>(
    documents: &'a [Option<&'a str>],
    parts: usize,
    total: usize,
) -> Vec<Run<'a>> {
    let mut runs = Vec::with_capacity(parts);
    let mut start = 0;
    let mut bytes = 0;
    for (row, document) in documents.iter().enumerate() {
        bytes += document.map_or(0, str::len);
        // Close the run once it reaches its share of the total.
        if runs.len() + 1 < parts && bytes * parts >= total * (runs.len() + 1) {
            runs.push(Run {
                first_row: start,
                documents: &documents[start..=row],
            });
            start = row + 1;
        }
    }
    if start < documents.len() || runs.is_empty() {
        runs.push(Run {
            first_row: start,
            documents: &documents[start..],
        });
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::split_by_bytes;

    fn split(sizes: &[Option<usize>], parts: usize) -> Vec<(usize, usize)> {
        let text = "x".repeat(sizes.iter().flatten().copied().max().unwrap_or(0));
        let documents: Vec<_> = sizes.iter().map(|size| size.map(|n| &text[..n])).collect();
        let total = sizes.iter().flatten().sum();
        split_by_bytes(&documents, parts, total)
            .into_iter()
            .map(|run| (run.first_row, run.documents.len()))
            .collect()
    }

    #[test]
    fn one_part_is_everything() {
        assert_eq!(split(&[Some(5), None, Some(1)], 1), [(0, 3)]);
        assert_eq!(split(&[], 1), [(0, 0)]);
    }

    #[test]
    fn parts_balance_bytes_and_cover_every_row() {
        assert_eq!(split(&[Some(1); 8], 4), [(0, 2), (2, 2), (4, 2), (6, 2)]);
        assert_eq!(
            split(&[Some(10), Some(1), Some(1), Some(10), None], 2),
            [(0, 2), (2, 3)]
        );
    }

    #[test]
    fn never_more_parts_than_asked_or_empty_parts() {
        let runs = split(&[Some(100), Some(1), Some(1)], 3);
        assert!(runs.len() <= 3);
        assert!(runs.iter().all(|&(_, len)| len > 0));
        assert_eq!(runs.iter().map(|&(_, len)| len).sum::<usize>(), 3);
    }
}
