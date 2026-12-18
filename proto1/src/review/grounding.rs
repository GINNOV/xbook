use super::*;
use anyhow::{Context, ensure};
use image::DynamicImage;

/// Supplied by the capture store, never by the writer. For text, file is the
/// complete current file even when the record owns just one segment.
pub struct Original<'a> {
    pub record: &'a EvidenceRecord,
    pub attribution: &'a str,
    pub file: &'a [u8],
}

fn passage<'a>(original: &'a Original, locator: &Locator) -> Result<&'a str> {
    let fields = original.record.fields();
    let file = std::str::from_utf8(original.file)?;
    let capture = &fields.capture;
    if let Locator::Time { start_ms, end_ms } = capture.locator {
        ensure!(
            start_ms < end_ms && *locator == capture.locator,
            "Invalid capture interval"
        );
    }
    let cited = match locator {
        Locator::Text {
            start_byte,
            end_byte,
        } => usize::try_from(*start_byte)?..usize::try_from(*end_byte)?,
        _ if *locator == capture.locator => 0..file.len(),
        _ => anyhow::bail!("Wrong locator for original"),
    };
    let quote = match capture.locator {
        Locator::Text { .. } => {
            let segment = crate::evidence::Segment {
                evidence: original.record.clone(),
                analysed: false,
                timeline: vec![],
            };
            let reference = crate::evidence::Original {
                evidence_id: fields.evidence_id.clone(),
                bytes: cited.clone(),
            };
            segment.lookup(file, &reference, 32768)?
        }
        Locator::Whole | Locator::Time { .. } => {
            ensure!(
                ContentHash::of(original.file) == fields.hash,
                "Evidence changed"
            );
            file.get(cited.clone())
                .context("Invalid citation boundaries")?
        }
        Locator::Region { .. } => anyhow::bail!("Expected text evidence"),
    };
    // A clipped command can remove a flag or invert a warning.
    ensure!(
        file[..cited.start]
            .rsplit('\n')
            .next()
            .unwrap()
            .trim()
            .is_empty()
            && file[cited.end..]
                .split('\n')
                .next()
                .unwrap()
                .trim()
                .is_empty(),
        "Clipped passage"
    );
    Ok(quote.trim())
}

fn visual(
    revision: &LessonRevision,
    original: &Original,
    citation: &Citation,
    statement: &str,
    read_region: &mut impl FnMut(&DynamicImage) -> Result<String>,
) -> Result<()> {
    let fields = original.record.fields();
    let (path, caption) = statement
        .strip_prefix("![[")
        .and_then(|s| s.split_once("]] "))
        .context("Expected original embed and caption")?;
    ensure!(
        RelativePath::try_from(path.to_owned())? == fields.path
            && revision.asset_hashes.get(&fields.path) == Some(&fields.hash),
        "Unregistered image path or hash"
    );
    ensure!(
        ContentHash::of(original.file) == fields.hash,
        "Original image changed"
    );
    if let (SourceId::Image(hash), EvidenceKind::Image) =
        (&fields.capture.source_id, &fields.capture.kind)
    {
        ensure!(hash == &fields.hash, "Image identity mismatch");
    }
    let image = image::load_from_memory(original.file).context("Unreadable original image")?;
    let Locator::Region {
        x,
        y,
        width,
        height,
    } = citation.original_locator
    else {
        anyhow::bail!("Missing visual region")
    };
    ensure!(
        matches!(fields.capture.locator, Locator::Whole)
            || fields.capture.locator == citation.original_locator,
        "Region differs from capture"
    );
    ensure!(
        width > 0
            && height > 0
            && x.checked_add(width).is_some_and(|r| r <= image.width())
            && y.checked_add(height).is_some_and(|b| b <= image.height()),
        "Region outside original image"
    );
    let text = read_region(&image.crop_imm(x, y, width, height))
        .map_err(|_| anyhow::anyhow!("Region reader unavailable"))?;
    ensure!(
        !caption.trim().is_empty() && caption == text.trim() && !caption.contains("!["),
        "Caption differs from region text"
    );
    Ok(())
}

pub(super) fn verify(
    draft: &Draft,
    claim: &ClaimRecord,
    originals: &[Original],
    read_region: &mut impl FnMut(&DynamicImage) -> Result<String>,
) -> Result<()> {
    let section = draft
        .sections
        .iter()
        .find(|s| s.record.section_id == claim.section_id)
        .context("Unknown section")?;
    ensure!(
        claim.revision_id == draft.revision.revision_id,
        "Stale claim revision"
    );
    ensure!(
        !claim.statement.trim().is_empty()
            && section.text.lines().any(|line| line == claim.statement),
        "Claim missing from draft"
    );
    ensure!(!claim.citations.is_empty(), "Missing citation");
    for citation in &claim.citations {
        let mut matches = originals
            .iter()
            .filter(|o| o.record.fields().evidence_id == citation.evidence_id);
        let original = matches.next().context("Missing original")?;
        ensure!(matches.next().is_none(), "Ambiguous original");
        validate_capture(
            draft.revision.run_id,
            draft.source,
            section.record,
            original.record,
            original.attribution,
            citation,
        )?;
        match original.record.fields().capture.kind {
            EvidenceKind::Frame | EvidenceKind::Image => visual(
                draft.revision,
                original,
                citation,
                &claim.statement,
                read_region,
            )?,
            EvidenceKind::Ocr => anyhow::bail!("OCR alone lacks the original image"),
            _ => {
                let quote = passage(original, &citation.original_locator)?;
                ensure!(
                    !claim.statement.contains("![") && claim.statement == quote,
                    "Statement differs from cited passage (original: {quote:?})"
                );
            }
        }
    }
    Ok(())
}

pub(super) fn validate_capture(
    run_id: RunId,
    source: &SourceId,
    section: &SectionRecord,
    record: &EvidenceRecord,
    attribution: &str,
    citation: &Citation,
) -> Result<()> {
    let fields = record.fields();
    let capture = &fields.capture;
    ensure!(
        fields.evidence_id == citation.evidence_id
            && capture.run_id == run_id
            && &capture.source_id == source
            && section.evidence.contains(&citation.evidence_id)
            && capture.outcome == Outcome::Complete,
        "Wrong or incomplete capture"
    );
    ensure!(fields.hash == citation.hash, "Citation hash mismatch");
    ensure!(
        !citation.attribution.trim().is_empty() && citation.attribution == attribution,
        "Attribution mismatch"
    );
    Ok(())
}
