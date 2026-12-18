//! Reader allocation admission is independent of the work meter.
use super::*;

/// Admit (offset, count) before reading forms or allocating generated slots.
pub fn read_forms_with_admission(
    source: &str,
    meter: Option<&mut WorkMeter<'_>>,
    admit: &mut dyn FnMut(usize, usize) -> Result<(), ParseError>,
) -> Result<Vec<Form>, ParseError> {
    let mut work = DEFAULT_WORK_ALLOWANCE;
    let mut fallback = move |units| allowance(&mut work, units);
    read_forms_internal(source, None, false, meter.unwrap_or(&mut fallback), admit).map(|x| x.0)
}

pub(super) fn read_forms_internal(
    source: &str,
    locations: Option<Option<&str>>,
    capture_sites: bool,
    meter: &mut WorkMeter<'_>,
    admit: &mut dyn FnMut(usize, usize) -> Result<(), ParseError>,
) -> Result<
    (
        Vec<Form>,
        source_metadata::Carets,
        source_snapshot::Capture,
        Vec<((usize, usize), usize)>,
    ),
    ParseError,
> {
    let source_positions = if locations.is_some() {
        charge(meter, source.len() as u64, 0..source.len())?;
        Some(source_metadata::Positions::new(source))
    } else {
        None
    };
    let mut reader = Reader {
        source,
        offset: 0,
        delimited_depth: 0,
        anonymous: None,
        logical_pending: VecDeque::new(),
        locations,
        capture: capture_sites.then(source_snapshot::Capture::default),
        raw_carets: Vec::new(),
        carets: source_metadata::Carets::new(),
        source_positions,
        meter,
        admit,
        work_failure: None,
    };
    let result = (|| {
        let mut forms = Vec::new();
        loop {
            reader.padding();
            if reader.peek().is_none() {
                return Ok(forms);
            }
            if let Some(form) = reader.form()? {
                forms.push(form);
            }
        }
    })();
    if let Some(failure) = reader.work_failure {
        return Err(failure);
    }
    result.map(|forms| {
        (
            forms,
            reader.carets,
            reader.capture.unwrap_or_default(),
            reader.raw_carets,
        )
    })
}
