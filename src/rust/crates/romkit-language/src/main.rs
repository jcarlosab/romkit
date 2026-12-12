use romkit_language::Detector;
use std::io::{BufRead, Write};

fn main() -> std::io::Result<()> {
    let detector = Detector::default();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in std::io::stdin().lock().lines() {
        let result = detector.classify(&line?);
        writeln!(
            out,
            "{:?}\t{:?}\t{:?}\t{:?}\t{:?}",
            result.verdict, result.reason, result.best_language, result.best_score, result.margin
        )?;
    }
    out.flush()
}
