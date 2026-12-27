// Copyright (c) 2026 Alejandro Gonzales-Irribarren <alejandrxgzi@gmail.com>
// Distributed under the terms of the GNU General Public License v3.0.

//! Work on several threads if the `parallel` feature is on, else on one.

/// Applies `each` to every item and keeps the order.
pub(crate) fn map<T: Send, R: Send>(items: Vec<T>, each: impl Fn(T) -> R + Sync + Send) -> Vec<R> {
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        items.into_par_iter().map(each).collect()
    }
    #[cfg(not(feature = "parallel"))]
    items.into_iter().map(each).collect()
}

/// Writes what `text` makes of every item, in order. `text` gets the items in
/// groups with the number of the first, and appends to its buffer.
#[cfg(feature = "align")]
pub(crate) fn write_in_order<T: Sync, E: Send + From<std::io::Error>>(
    items: &[T],
    group: usize,
    out: &mut (impl std::io::Write + Send),
    text: impl Fn(usize, &[T], &mut Vec<u8>) -> Result<(), E> + Sync,
) -> Result<(), E> {
    #[cfg(feature = "parallel")]
    let threads = rayon::current_num_threads();
    #[cfg(not(feature = "parallel"))]
    let threads = 1;
    // While a round is written the next one is made.
    let mut done: Vec<Vec<u8>> = Vec::new();
    for (round, items) in items.chunks(group * 8 * threads).enumerate() {
        let first = round * group * 8 * threads;
        let make = || {
            let groups = items.chunks(group).enumerate().collect();
            map(groups, |(n, items)| {
                let mut buffer = Vec::new();
                text(first + n * group, items, &mut buffer).map(|()| buffer)
            })
            .into_iter()
            .collect::<Result<Vec<_>, E>>()
        };
        let mut write = || done.iter().try_for_each(|text| out.write_all(text));
        #[cfg(feature = "parallel")]
        let (written, made) = rayon::join(&mut write, make);
        #[cfg(not(feature = "parallel"))]
        let (written, made) = (write(), make());
        written?;
        done = made?;
    }
    done.iter().try_for_each(|text| out.write_all(text))?;
    Ok(())
}
