//! Selección de candidatos compatibles (`CandidateTableModel.select_compatible`).

use crate::model::TextCandidate;
use std::collections::{BTreeSet, HashMap};

/// Marca una interpretación por rango de bytes (terminador incluido).
///
/// `rows`: filas a considerar (todas si es `None`); `checked`: marcadas previamente,
/// que se conservan como en `add=True`.
pub fn select_compatible(
    candidates: &[TextCandidate],
    rows: Option<&[usize]>,
    checked: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let mut selected = checked.clone();
    let mut intervals: HashMap<&str, Vec<(u64, u64)>> = HashMap::new();
    let mut previous: Vec<usize> = selected.iter().copied().collect();
    previous.sort_by_key(|&r| candidates[r].offset);
    for row in previous {
        let c = &candidates[row];
        intervals
            .entry(&c.logical_path)
            .or_default()
            .push((c.offset, c.end()));
    }
    let all: Vec<usize> = (0..candidates.len()).collect();
    let mut ordered: Vec<usize> = rows.unwrap_or(&all).to_vec();
    ordered.sort_by(|&a, &b| {
        let (x, y) = (&candidates[a], &candidates[b]);
        x.logical_path
            .cmp(&y.logical_path)
            .then(x.offset.cmp(&y.offset))
            .then(y.confidence.total_cmp(&x.confidence))
            .then(y.length_bytes.cmp(&x.length_bytes))
            .then(x.encoding.cmp(&y.encoding))
    });
    for row in ordered {
        if selected.contains(&row) {
            continue;
        }
        let c = &candidates[row];
        let ranges = intervals.entry(&c.logical_path).or_default();
        let (start, end) = (c.offset, c.end());
        // `bisect_left(ranges, (start,))`: primer rango cuyo inicio no es menor.
        let position = ranges.partition_point(|r| r.0 < start);
        if position > 0 && ranges[position - 1].1 > start {
            continue;
        }
        if position < ranges.len() && ranges[position].0 < end {
            continue;
        }
        selected.insert(row);
        ranges.insert(position, (start, end));
    }
    selected
}
