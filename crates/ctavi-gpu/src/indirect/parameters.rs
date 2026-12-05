//! Opt-in constants-only draw batches. Argument bytes are copied on the GPU;
//! CPU preparation owns only root values and never reads draw arguments.

use crate::root_args::{Argument, Arguments};
use std::sync::atomic::{AtomicU64, Ordering};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;

pub(crate) const CAPACITY: usize = 256;

pub(crate) fn on() -> bool {
    crate::toggled!("CTAVI_INDIRECT_PARAMETERS")
}

pub(crate) fn compatible(run: &super::Run, call: &super::Call) -> bool {
    matches!(call.kind, 0 | 1) && call.kind == run.kind && call.pipeline == run.pipeline
        && call.single && run.single && !call.alone && !run.alone && !call.clamped
        && call.calls == run.calls && call.rebinds[1] == run.rebinds[1]
        && run.settled && call.epoch == run.epoch && call.buffer == run.buffer
        && call.step == run.step
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) kind: u32,
    pub(crate) constants: Vec<(u32, u32)>,
    pub(crate) constant_bytes: u32,
    pub(crate) stride: u32,
}

impl Layout {
    pub(crate) fn new(kind: u32, arguments: &Arguments) -> Option<Self> {
        let draw_bytes = match kind { 0 => 16, 1 => 20, _ => return None };
        let mut constants = Vec::new();
        let mut words = 0u32;
        for argument in arguments.iter() {
            let Argument::Constants { param, values } = argument else { return None };
            let count = u32::try_from(values.len()).ok()?;
            if count == 0 || param >= 64 { return None; }
            words = words.checked_add(count)?;
            constants.push((param, count));
        }
        if words == 0 || words > 64 { return None; }
        constants.sort_unstable();
        Some(Self { kind, constants, constant_bytes: words * 4, stride: words * 4 + draw_bytes })
    }

    pub(crate) fn values(&self, arguments: &Arguments) -> Option<Vec<u32>> {
        if Self::new(self.kind, arguments).as_ref() != Some(self) { return None; }
        let mut result = Vec::with_capacity(self.constant_bytes as usize / 4);
        for &(param, _) in &self.constants {
            let values = arguments.iter().find_map(|argument| match argument {
                Argument::Constants { param: found, values } if found == param => Some(values),
                _ => None,
            })?;
            result.extend_from_slice(values);
        }
        Some(result)
    }

    pub(crate) fn signature(&self, device: &ID3D12Device, root: &ID3D12RootSignature) -> Option<ID3D12CommandSignature> {
        let mut descriptors: Vec<_> = self.constants.iter().map(|&(param, count)| D3D12_INDIRECT_ARGUMENT_DESC {
            Type: D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT,
            Anonymous: D3D12_INDIRECT_ARGUMENT_DESC_0 {
                Constant: D3D12_INDIRECT_ARGUMENT_DESC_0_1 {
                    RootParameterIndex: param, DestOffsetIn32BitValues: 0, Num32BitValuesToSet: count,
                },
            },
        }).collect();
        descriptors.push(D3D12_INDIRECT_ARGUMENT_DESC {
            Type: if self.kind == 1 { D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED } else { D3D12_INDIRECT_ARGUMENT_TYPE_DRAW },
            ..Default::default()
        });
        let mut signature = None;
        // SAFETY: callers derive the layout from this root signature's constant parameters.
        unsafe { device.CreateCommandSignature(&D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: self.stride, NumArgumentDescs: descriptors.len() as u32,
            pArgumentDescs: descriptors.as_ptr(), NodeMask: 0,
        }, root, &mut signature).ok()? };
        signature
    }
}

pub(crate) struct Storage {
    pub(crate) upload: ID3D12Resource,
    pub(crate) mapped: usize,
    pub(crate) packed: ID3D12Resource,
    pub(crate) signature: ID3D12CommandSignature,
}

impl Storage {
    pub(crate) fn for_list(list: &crate::host::HostList, layout: &Layout, root: &ID3D12RootSignature) -> Option<Self> {
        let host = crate::host::host()?;
        let signature = cached_signature(&host.device, root, layout)?;
        let size = u64::from(layout.stride) * CAPACITY as u64;
        let (upload, mapped) = list.upload(host, size)?;
        let packed = list.copy_scratch(size)?;
        list.keep(&signature);
        list.keep(root);
        Some(Self { upload, mapped: mapped as usize, packed, signature })
    }
}

fn cached_signature(device: &ID3D12Device, root: &ID3D12RootSignature, layout: &Layout) -> Option<ID3D12CommandSignature> {
    type Entry = (ID3D12RootSignature, Layout, ID3D12CommandSignature);
    thread_local! { static CACHE: std::cell::RefCell<Vec<Entry>> = const { std::cell::RefCell::new(Vec::new()) }; }
    CACHE.with_borrow_mut(|cache| {
        if let Some((_, _, signature)) = cache.iter().find(|(held, shape, _)| held.as_raw() == root.as_raw() && shape == layout) {
            return Some(signature.clone());
        }
        let signature = layout.signature(device, root)?;
        if cache.len() == 16 { cache.remove(0); }
        cache.push((root.clone(), layout.clone(), signature.clone()));
        Some(signature)
    })
}

pub(crate) struct Batch {
    layout: Layout,
    root: ID3D12RootSignature,
    source: ID3D12Resource,
    records: Vec<(u64, Vec<u32>)>,
    storage: Option<Storage>,
}

impl Batch {
    pub(crate) fn new(kind: u32, root: &ID3D12RootSignature, source: &ID3D12Resource, at: u64, arguments: &Arguments) -> Option<Self> {
        let layout = Layout::new(kind, arguments)?;
        let values = layout.values(arguments)?;
        Some(Self { layout, root: root.clone(), source: source.clone(), records: vec![(at, values)], storage: None })
    }

    pub(crate) fn append(&mut self, at: u64, arguments: &Arguments,
        allocate: impl FnOnce(&Layout, &ID3D12RootSignature) -> Option<Storage>) -> bool
    {
        if self.records.len() >= CAPACITY { return false; }
        let Some(values) = self.layout.values(arguments) else { return false };
        if self.storage.is_none() {
            let Some(storage) = allocate(&self.layout, &self.root) else { return false };
            self.storage = Some(storage);
        }
        self.records.push((at, values));
        true
    }

    pub(crate) fn record(&self, list: &ID3D12GraphicsCommandList) -> bool {
        let Some(storage) = &self.storage else { return false };
        use crate::indirect::transition;
        // SAFETY: callers retain these allocations through completion. The source
        // is clamped and INDIRECT_ARGUMENT; pooled packed storage starts COMMON.
        unsafe {
            list.ResourceBarrier(&[
                transition(&self.source, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COPY_SOURCE),
                transition(&storage.packed, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST),
            ]);
            for (index, (source_at, values)) in self.records.iter().enumerate() {
                let offset = index * self.layout.stride as usize;
                std::ptr::copy_nonoverlapping(values.as_ptr().cast::<u8>(),
                    (storage.mapped as *mut u8).add(offset), self.layout.constant_bytes as usize);
                list.CopyBufferRegion(&storage.packed, offset as u64, &storage.upload, offset as u64, u64::from(self.layout.constant_bytes));
                list.CopyBufferRegion(&storage.packed, offset as u64 + u64::from(self.layout.constant_bytes),
                    &self.source, *source_at, u64::from(self.layout.stride - self.layout.constant_bytes));
            }
            list.ResourceBarrier(&[
                transition(&self.source, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
                transition(&storage.packed, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
            ]);
            list.ExecuteIndirect(&storage.signature, self.records.len() as u32, &storage.packed, 0, None, 0);
            list.ResourceBarrier(&[transition(&storage.packed, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COMMON)]);
        }
        let mut offset = 0;
        let values = &self.records.last().expect("a batch has a first record").1;
        for &(param, count) in &self.layout.constants {
            let end = offset + count as usize;
            Argument::Constants { param, values: &values[offset..end] }.emit(list, false, None);
            offset = end;
        }
        BATCHES.fetch_add(1, Ordering::Relaxed);
        DRAWS.fetch_add(self.records.len() as u64, Ordering::Relaxed);
        true
    }
}

static BATCHES: AtomicU64 = AtomicU64::new(0);
static DRAWS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn line(frames: f64) {
    if !on() || !crate::asked_for!("CTAVI_INDIRECT_PARAMETER_STATS") { return; }
    let batches = BATCHES.swap(0, Ordering::Relaxed) as f64 / frames;
    let draws = DRAWS.swap(0, Ordering::Relaxed) as f64 / frames;
    tracing::info!("indirect parameters per frame: batches={batches:.1} draws={draws:.1} saved-executions={:.1}", draws - batches);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_canonical_and_rejects_incompatible_arguments() {
        let mut arguments = Arguments::default();
        arguments.constants(3, &[7]);
        arguments.constants(0, &[1, 2]);
        let layout = Layout::new(0, &arguments).unwrap();
        assert_eq!(layout.constants, [(0, 2), (3, 1)]);
        assert_eq!(layout.stride, 28);
        assert_eq!(layout.values(&arguments), Some(vec![1, 2, 7]));
        assert_eq!(Layout::new(1, &arguments).unwrap().stride, 32);
        assert!(Layout::new(2, &arguments).is_none());
        assert!(Layout::new(10, &arguments).is_none());
        arguments.constants(0, &[9]);
        assert!(layout.values(&arguments).is_none());
        arguments.view(4, crate::root_args::Kind::Table, 256);
        assert!(Layout::new(0, &arguments).is_none());
        assert!(Layout::new(0, &Arguments::default()).is_none());
    }
}