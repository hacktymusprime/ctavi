//! Resolved root values independent of D3D12 recording. Snapshots own their
//! constants but not referenced resources; callers retain those on the list.

use super::{Kind, RootArgs};
use windows::Win32::Graphics::Direct3D12::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Argument<'a> {
    Constants { param: u32, values: &'a [u32] },
    View { param: u32, kind: Kind, value: u64 },
}

impl Argument<'_> {
    #[cfg(test)]
    fn needed(self, held: Option<&mut RootArgs>) -> bool {
        let Some(held) = held else { return true };
        match self {
            Self::Constants { param, values } => held.constants(param, values),
            Self::View { param, kind, value } => held.view(param, kind, value),
        }
    }

    pub(crate) fn emit(self, list: &ID3D12GraphicsCommandList, compute: bool, held: Option<&mut RootArgs>) {
        let span = match (self, if compute { None } else { held }) {
            (Self::Constants { param, values }, Some(held)) => {
                let range = held.constants_span(param, values);
                if range.is_empty() {
                    return;
                }
                Some(range)
            }
            (Self::View { param, kind, value }, Some(held)) => {
                if !held.view(param, kind, value) {
                    return;
                }
                None
            }
            (_, None) => None,
        };
        // SAFETY: callers provide an open list with a matching root signature,
        // valid parameter values and resources retained through execution.
        unsafe {
            match self {
                Self::Constants { param, values } => {
                    let range = span.unwrap_or(0..values.len());
                    let changed = &values[range.clone()];
                    if compute {
                        list.SetComputeRoot32BitConstants(param, changed.len() as u32, changed.as_ptr().cast(), range.start as u32);
                    } else {
                        list.SetGraphicsRoot32BitConstants(param, changed.len() as u32, changed.as_ptr().cast(), range.start as u32);
                    }
                }
                Self::View { param, kind, value } => {
                    let table = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value };
                    match (compute, kind) {
                        (false, Kind::Cbv) => list.SetGraphicsRootConstantBufferView(param, value),
                        (false, Kind::Srv) => list.SetGraphicsRootShaderResourceView(param, value),
                        (false, Kind::Uav) => list.SetGraphicsRootUnorderedAccessView(param, value),
                        (false, Kind::Table) => list.SetGraphicsRootDescriptorTable(param, table),
                        (true, Kind::Cbv) => list.SetComputeRootConstantBufferView(param, value),
                        (true, Kind::Srv) => list.SetComputeRootShaderResourceView(param, value),
                        (true, Kind::Uav) => list.SetComputeRootUnorderedAccessView(param, value),
                        (true, Kind::Table) => list.SetComputeRootDescriptorTable(param, table),
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Arguments {
    constants: Vec<(u32, Vec<u32>)>,
    views: Vec<(u32, Kind, u64)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub(crate) layout: bool,
    pub(crate) constants: bool,
    pub(crate) descriptors: bool,
    pub(crate) tables: bool,
}

impl Arguments {
    pub(crate) fn clear(&mut self) {
        self.constants.clear();
        self.views.clear();
    }

    pub(crate) fn record(&mut self, argument: Argument<'_>) {
        match argument {
            Argument::Constants { param, values } => self.constants(param, values),
            Argument::View { param, kind, value } => self.view(param, kind, value),
        }
    }

    pub(crate) fn constants(&mut self, param: u32, values: &[u32]) {
        self.views.retain(|entry| entry.0 != param);
        match self.constants.iter_mut().find(|entry| entry.0 == param) {
            Some((_, held)) => {
                held.clear();
                held.extend_from_slice(values);
            }
            None => self.constants.push((param, values.to_vec())),
        }
    }

    pub(crate) fn view(&mut self, param: u32, kind: Kind, value: u64) {
        self.constants.retain(|entry| entry.0 != param);
        match self.views.iter_mut().find(|entry| entry.0 == param) {
            Some(held) => *held = (param, kind, value),
            None => self.views.push((param, kind, value)),
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Argument<'_>> {
        self.constants.iter().map(|(param, values)| Argument::Constants { param: *param, values })
            .chain(self.views.iter().map(|&(param, kind, value)| Argument::View { param, kind, value }))
    }

    pub(crate) fn changes(&self, before: &Self) -> Changes {
        let mut changes = Changes {
            layout: self.constants.len() != before.constants.len() || self.views.len() != before.views.len(),
            ..Changes::default()
        };
        for argument in self.iter() {
            match argument {
                Argument::Constants { param, values } => {
                    match before.constants.iter().find(|entry| entry.0 == param) {
                        Some((_, held)) if held.len() == values.len() => changes.constants |= held != values,
                        _ => changes.layout = true,
                    }
                }
                Argument::View { param, kind, value } => {
                    match before.views.iter().find(|entry| entry.0 == param) {
                        Some(&(_, held_kind, held)) if held_kind == kind => {
                            if kind == Kind::Table {
                                changes.tables |= value != held;
                            } else {
                                changes.descriptors |= value != held;
                            }
                        }
                        _ => changes.layout = true,
                    }
                }
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparing_owns_values_without_marking_them_bound() {
        let mut held = RootArgs::default();
        let mut prepared = Arguments::default();
        let mut values = [11, 22];
        prepared.record(Argument::Constants { param: 0, values: &values });
        prepared.record(Argument::View { param: 1, kind: Kind::Table, value: 256 });
        values.fill(99);
        assert_eq!(prepared.iter().next(), Some(Argument::Constants { param: 0, values: &[11, 22] }));
        for argument in prepared.iter() {
            assert!(argument.needed(Some(&mut held)));
            assert!(!argument.needed(Some(&mut held)));
            assert!(argument.needed(None));
        }
        held.clear();
        for argument in prepared.iter() {
            assert!(argument.needed(Some(&mut held)));
        }
    }

    #[test]
    fn discarded_preparation_does_not_change_bound_values() {
        let mut held = RootArgs::default();
        let original = Argument::Constants { param: 0, values: &[5, 6] };
        assert!(original.needed(Some(&mut held)));
        let mut discarded = Arguments::default();
        discarded.record(Argument::Constants { param: 0, values: &[7, 8] });
        discarded.clear();
        assert!(!original.needed(Some(&mut held)));
        assert_eq!(discarded.iter().count(), 0);
    }

    #[test]
    fn prepared_parameter_has_one_final_kind() {
        let mut prepared = Arguments::default();
        prepared.constants(0, &[1]);
        let before = prepared.clone();
        prepared.view(0, Kind::Srv, 256);
        assert!(prepared.changes(&before).layout);
        assert_eq!(prepared.iter().count(), 1);
        prepared.constants(0, &[2]);
        assert_eq!(prepared.iter().count(), 1);
        assert_eq!(prepared.changes(&before), Changes { constants: true, ..Changes::default() });
    }
}