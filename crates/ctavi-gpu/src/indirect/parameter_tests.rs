use crate::indirect::tests::WarpHarness;
use windows::core::s;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SHADER: &str = r#"
#define RS "RootConstants(num32BitConstants=2,b0),RootConstants(num32BitConstants=1,b1),RootConstants(num32BitConstants=1,b2)"
cbuffer Draw : register(b0) { uint column; uint value; }
cbuffer Extra : register(b1) { uint extra; }
cbuffer Fixed : register(b2) { uint fixedValue; }
[RootSignature(RS)]
float4 vertex(uint id : SV_VertexID) : SV_Position {
    float2 position = float2((id << 1) & 2, id & 2);
    return float4(position * float2(2, -2) + float2(-1, 1), 0, 1);
}
uint pixel(float4 position : SV_Position) : SV_Target {
    if (uint(position.x) != column) discard;
    return value + extra + fixedValue;
}
"#;

#[test]
fn warp_indirect_draw_constants_match_direct_draws_and_restore_state() {
    check_draw_constants(false);
}

#[test]
fn warp_indirect_indexed_constants_match_direct_draws_and_restore_state() {
    check_draw_constants(true);
}

fn check_draw_constants(indexed: bool) {
    let Some(mut gpu) = WarpHarness::new() else {
        eprintln!("SKIPPED: WARP unavailable; indirect draw constants not exercised");
        return;
    };
    let vertex = crate::host::compile(SHADER, s!("vertex"), s!("vs_5_1")).unwrap();
    let pixel = crate::host::compile(SHADER, s!("pixel"), s!("ps_5_1")).unwrap();
    // SAFETY: shader blobs remain alive through root signature and pipeline creation.
    let root: ID3D12RootSignature = unsafe { gpu.device.CreateRootSignature(0, vertex.as_slice()).unwrap() };
    let mut description = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        VS: D3D12_SHADER_BYTECODE { pShaderBytecode: vertex.as_slice().as_ptr().cast(), BytecodeLength: vertex.as_slice().len() },
        PS: D3D12_SHADER_BYTECODE { pShaderBytecode: pixel.as_slice().as_ptr().cast(), BytecodeLength: pixel.as_slice().len() },
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE,
            DepthClipEnable: true.into(), ..Default::default()
        },
        DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(), StencilEnable: false.into(), ..Default::default()
        },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    description.RTVFormats[0] = DXGI_FORMAT_R32_UINT;
    description.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    // SAFETY: complete graphics pipeline description, live shader blobs and root signature.
    let pipeline: ID3D12PipelineState = unsafe { gpu.device.CreateGraphicsPipelineState(&description).unwrap() };
    // SAFETY: release the owned clone in the API description after pipeline creation.
    unsafe { std::mem::ManuallyDrop::drop(&mut description.pRootSignature) };
    let texture_description = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 5, Height: 1,
        DepthOrArraySize: 1, MipLevels: 1, Format: DXGI_FORMAT_R32_UINT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default()
    };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: valid single-sample integer render target and RTV heap descriptions.
    let (heap, target) = unsafe {
        gpu.device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            D3D12_HEAP_FLAG_NONE, &texture_description, D3D12_RESOURCE_STATE_RENDER_TARGET,
            None, &mut texture,
        ).unwrap();
        let heap: ID3D12DescriptorHeap = gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default()
        }).unwrap();
        let target = heap.GetCPUDescriptorHandleForHeapStart();
        gpu.device.CreateRenderTargetView(texture.as_ref().unwrap(), None, target);
        (heap, target)
    };
    let texture = texture.unwrap();
    let (readback, mapped, _) = gpu.shared_buffer(256);
    let records = [[1u32, 11, 101], [2, 22, 202], [3, 33, 303], [3, 44, 404]];
    let mut packed = Vec::new();
    for record in records {
        packed.extend_from_slice(&record);
        packed.extend_from_slice(&[3, 1, 0, 0]);
        if indexed {
            packed.push(0);
        }
    }
    let (indices, index_ptr, index_gpu) = gpu.upload_buffer(12);
    // SAFETY: three uint indices fit in the idle mapped upload allocation.
    unsafe { std::ptr::copy_nonoverlapping([0u32, 1, 2].as_ptr(), index_ptr.cast::<u32>(), 3) };
    let (arguments, argument_ptr, _) = gpu.upload_buffer((packed.len() * 4) as u64);
    // SAFETY: mapped upload allocation covers all packed records and is idle.
    unsafe { std::ptr::copy_nonoverlapping(packed.as_ptr(), argument_ptr.cast::<u32>(), packed.len()) };
    let mut descriptors = [D3D12_INDIRECT_ARGUMENT_DESC::default(); 3];
    descriptors[0].Type = D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT;
    descriptors[0].Anonymous.Constant = D3D12_INDIRECT_ARGUMENT_DESC_0_1 {
        RootParameterIndex: 0, DestOffsetIn32BitValues: 0, Num32BitValuesToSet: 2,
    };
    descriptors[1].Type = D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT;
    descriptors[1].Anonymous.Constant = D3D12_INDIRECT_ARGUMENT_DESC_0_1 {
        RootParameterIndex: 1, DestOffsetIn32BitValues: 0, Num32BitValuesToSet: 1,
    };
    descriptors[2].Type = if indexed { D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED } else { D3D12_INDIRECT_ARGUMENT_TYPE_DRAW };
    let mut signature: Option<ID3D12CommandSignature> = None;
    // SAFETY: constants correspond to the supplied root signature; each record ends in the selected draw arguments.
    unsafe {
        gpu.device.CreateCommandSignature(&D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: if indexed { 32 } else { 28 }, NumArgumentDescs: 3, pArgumentDescs: descriptors.as_ptr(), NodeMask: 0,
        }, &root, &mut signature).unwrap();
    }
    let signature = signature.unwrap();
    let prepared_records = records.map(|record| {
        let mut prepared = crate::root_args::Arguments::default();
        prepared.constants(0, &record[..2]);
        prepared.constants(1, &record[2..]);
        prepared
    });
    let draw_words = if indexed { 5 } else { 4 };
    let mut source_words = Vec::new();
    for _ in records {
        source_words.extend_from_slice(&[3u32, 1, 0, 0]);
        if indexed { source_words.push(0); }
    }
    let source_bytes = (source_words.len() * 4) as u64;
    let (source_upload, source_ptr, _) = gpu.upload_buffer(source_bytes);
    let gpu_source = gpu.default_uav(source_bytes);
    // SAFETY: the idle upload allocation holds every source draw record.
    unsafe { std::ptr::copy_nonoverlapping(source_words.as_ptr(), source_ptr.cast::<u32>(), source_words.len()) };
    let mut results = Vec::new();
    for mode in ["direct", "prepared", "indirect", "packed", "capacity"] {
        let mut held = crate::root_args::RootArgs::default();
        let mut packed_batch = None;
        let packing = matches!(mode, "packed" | "capacity");
        // SAFETY: all resources and descriptors live until the fence; mappings are read only after completion.
        unsafe {
            if mode != "direct" {
                gpu.list.ResourceBarrier(&[crate::indirect::transition(&texture,
                    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            }
            gpu.list.SetGraphicsRootSignature(&root);
            gpu.list.SetPipelineState(&pipeline);
            gpu.list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            gpu.list.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW {
                BufferLocation: index_gpu, SizeInBytes: 12, Format: DXGI_FORMAT_R32_UINT,
            }));
            gpu.list.RSSetViewports(&[D3D12_VIEWPORT { Width: 5.0, Height: 1.0, MaxDepth: 1.0, ..Default::default() }]);
            gpu.list.RSSetScissorRects(&[RECT { right: 5, bottom: 1, ..Default::default() }]);
            gpu.list.OMSetRenderTargets(1, Some(&target), false, None);
            gpu.list.ClearRenderTargetView(target, &[0.0; 4], None);
            gpu.list.SetGraphicsRoot32BitConstant(2, 7, 0);
            gpu.list.SetGraphicsRoot32BitConstants(0, 2, [0u32, 99].as_ptr().cast(), 0);
            gpu.list.SetGraphicsRoot32BitConstant(1, 100, 0);
            gpu.list.DrawInstanced(3, 1, 0, 0);
            if packing {
                use super::parameters::{Batch, Storage, CAPACITY};
                gpu.list.ResourceBarrier(&[crate::indirect::transition(&gpu_source,
                    D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
                gpu.list.CopyBufferRegion(&gpu_source, 0, &source_upload, 0, source_bytes);
                gpu.list.ResourceBarrier(&[crate::indirect::transition(&gpu_source,
                    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT)]);
                let mut batch = Batch::new(u32::from(indexed), &root, &gpu_source, 0, &prepared_records[0]).unwrap();
                assert!(!batch.record(&gpu.list));
                assert!(!batch.append(0, &prepared_records[1], |_, _| None));
                let mut wrong_layout = prepared_records[1].clone();
                wrong_layout.constants(1, &[1, 2]);
                assert!(!batch.append(0, &wrong_layout, |_, _| panic!("layout checked before allocation")));
                for (index, prepared) in prepared_records.iter().enumerate().skip(1) {
                    assert!(batch.append((index * draw_words * 4) as u64, prepared, |layout, root| {
                        let bytes = u64::from(layout.stride) * CAPACITY as u64;
                        let (upload, mapped, _) = gpu.upload_buffer(bytes);
                        Some(Storage { upload, mapped: mapped as usize, packed: gpu.default_uav(bytes),
                            signature: layout.signature(&gpu.device, root).unwrap() })
                    }));
                }
                if mode == "capacity" {
                    for _ in records.len()..CAPACITY {
                        assert!(batch.append((3 * draw_words * 4) as u64, &prepared_records[3],
                            |_, _| panic!("reuse the existing allocation")));
                    }
                    assert!(!batch.append(0, &prepared_records[0], |_, _| panic!("capacity checked before allocation")));
                }
                assert!(batch.record(&gpu.list));
                gpu.list.ResourceBarrier(&[crate::indirect::transition(&gpu_source,
                    D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COMMON)]);
                packed_batch = Some(batch);
            } else if mode == "indirect" {
                gpu.list.ExecuteIndirect(&signature, records.len() as u32, &arguments, 0, None, 0);
            } else {
                for (record, prepared) in records.iter().zip(&prepared_records) {
                    if mode == "prepared" {
                        for argument in prepared.iter() {
                            argument.emit(&gpu.list, false, Some(&mut held));
                        }
                    } else {
                        gpu.list.SetGraphicsRoot32BitConstants(0, 2, record.as_ptr().cast(), 0);
                        gpu.list.SetGraphicsRoot32BitConstant(1, record[2], 0);
                    }
                    if indexed {
                        gpu.list.DrawIndexedInstanced(3, 1, 0, 0, 0);
                    } else {
                        gpu.list.DrawInstanced(3, 1, 0, 0);
                    }
                }
                gpu.list.SetGraphicsRoot32BitConstants(0, 2, [0u32; 2].as_ptr().cast(), 0);
                gpu.list.SetGraphicsRoot32BitConstant(1, 0, 0);
            }
            gpu.list.DrawInstanced(3, 1, 0, 0);
            if mode == "direct" {
                gpu.list.SetGraphicsRoot32BitConstants(0, 2, [4u32, 55].as_ptr().cast(), 0);
                gpu.list.SetGraphicsRoot32BitConstant(1, 505, 0);
            } else {
                held.clear();
                let mut restored = crate::root_args::Arguments::default();
                restored.constants(0, &[4, 55]);
                restored.constants(1, &[505]);
                for argument in restored.iter() {
                    argument.emit(&gpu.list, false, Some(&mut held));
                }
            }
            gpu.list.DrawInstanced(3, 1, 0, 0);
            gpu.list.ResourceBarrier(&[crate::indirect::transition(&texture,
                D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            let mut source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(texture.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, ..Default::default()
            };
            let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(readback.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: DXGI_FORMAT_R32_UINT, Width: 5, Height: 1, Depth: 1, RowPitch: 256,
                    },
                } },
            };
            gpu.list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
            std::mem::ManuallyDrop::drop(&mut source.pResource);
            std::mem::ManuallyDrop::drop(&mut destination.pResource);
        }
        gpu.submit_and_wait();
        // SAFETY: the fence completed the copy of five uint pixels into the mapped buffer.
        let pixels = unsafe { std::slice::from_raw_parts(mapped.cast::<u32>(), 5).to_vec() };
        assert_eq!(pixels, [if packing { 206 } else { 7 }, 119, 231, 455, 567], "mode={mode}");
        results.push(pixels);
        drop(packed_batch);
    }
    assert_eq!(results[0], results[1]);
    assert_eq!(results[0], results[2]);
    assert_eq!(results[0][1..], results[3][1..]);
    assert_eq!(results[3], results[4]);
    drop(indices);
    drop(heap);
    eprintln!("WARP executed direct, prepared, indirect and GPU-packed draws (indexed={indexed}): parameters, ordering, reset and restoration match");
}