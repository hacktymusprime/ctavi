use super::*;
use windows::core::s;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT;

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=2,b0)"
cbuffer Params : register(b0) { uint column; uint value; }
[RootSignature(RS)]
float4 vertex(uint id : SV_VertexID) : SV_Position {
    float2 position = float2((id << 1) & 2, id & 2);
    return float4(position * float2(2,-2) + float2(-1,1),0,1);
}
uint pixel(float4 position : SV_Position) : SV_Target {
    if (uint(position.x) != column) discard;
    return value;
}
"#;

fn title_buffer() -> (This, *mut u8) {
    let words = [1u32, 0, 0, 0, 4096, 0, 1, 0x0001_0001, 0, 1, 0, 1, 0, 0];
    // SAFETY: these arrays match the console's plain resource/heap descriptions.
    let (desc, heap) = unsafe {
        (std::mem::transmute::<[u32; 14], crate::resource::ResourceDesc>(words),
            std::mem::transmute::<[u32; 5], crate::resource::HeapProperties>([1, 0, 0, 0, 0]))
    };
    let mut resource = std::ptr::null();
    assert_eq!(crate::resource::create_committed(std::ptr::null(), &heap, 0, &desc, 0,
        std::ptr::null(), &crate::object::IUNKNOWN, &mut resource), crate::object::S_OK);
    (resource, crate::resource::buffer_bytes(resource).unwrap().0)
}

#[test]
fn live_parameter_draws_survive_flush_close_and_reset() {
    let Some(host) = crate::host::host() else {
        eprintln!("SKIPPED: D3D12 unavailable; live parameter draws not exercised");
        return;
    };
    let vertex = crate::host::compile(SOURCE, s!("vertex"), s!("vs_5_1")).unwrap();
    let pixel = crate::host::compile(SOURCE, s!("pixel"), s!("ps_5_1")).unwrap();
    // SAFETY: live synthetic shader bytecode through creation.
    let root: ID3D12RootSignature = unsafe { host.device.CreateRootSignature(0, vertex.as_slice()).unwrap() };
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        VS: D3D12_SHADER_BYTECODE { pShaderBytecode: vertex.as_slice().as_ptr().cast(), BytecodeLength: vertex.as_slice().len() },
        PS: D3D12_SHADER_BYTECODE { pShaderBytecode: pixel.as_slice().as_ptr().cast(), BytecodeLength: pixel.as_slice().len() },
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, NumRenderTargets: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    desc.RTVFormats[0] = DXGI_FORMAT_R32_UINT;
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    // SAFETY: complete pipeline and live shader/root references.
    let pso = unsafe { host.device.CreateGraphicsPipelineState(&desc).unwrap() };
    // SAFETY: release the owned root clone after pipeline creation.
    unsafe { std::mem::ManuallyDrop::drop(&mut desc.pRootSignature) };
    let shader = crate::pipeline::synthetic_constants_shader((0..2).map(|index| ctavi_shader::emit::UserData {
        index, slot: 0, root: RootType::Constants, dword: index,
    }).collect());
    let pipeline = crate::pipeline::synthetic_pipeline(HostPipeline {
        compute: false, mesh: false, pso, root, stages: vec![crate::pipeline::host::Stage {
            shader, user_data: Some((0, 2)), root_cbvs: Vec::new(), root_srvs: Vec::new(), root_uavs: Vec::new(),
        }], slots: 0, inputs: Vec::new(), rects: false, name: "synthetic-parameters".into(),
        state: String::new(),
    });
    let texture_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 5, Height: 1, DepthOrArraySize: 1,
        MipLevels: 1, Format: DXGI_FORMAT_R32_UINT,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default()
    };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: complete synthetic target description and RTV heap.
    let (heap, target) = unsafe {
        host.device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            D3D12_HEAP_FLAG_NONE, &texture_desc, D3D12_RESOURCE_STATE_RENDER_TARGET, None, &mut texture).unwrap();
        let heap: ID3D12DescriptorHeap = host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default()
        }).unwrap();
        let target = heap.GetCPUDescriptorHandleForHeapStart();
        host.device.CreateRenderTargetView(texture.as_ref().unwrap(), None, target);
        (heap, target)
    };
    let texture = texture.unwrap();
    let (arguments, argument_ptr) = title_buffer();
    let (indices, index_ptr) = title_buffer();
    // SAFETY: idle title allocations cover all initialized records and indices.
    unsafe {
        for index in 0..8 {
            std::ptr::copy_nonoverlapping([3u32, 1, 0, 0, 0].as_ptr(), argument_ptr.add(index * 32).cast::<u32>(), 5);
        }
        std::ptr::copy_nonoverlapping([0u32, 1, 2].as_ptr(), index_ptr.cast::<u32>(), 3);
    }
    let (readback, mapped) = host.shared_buffer(256).unwrap();
    let list = host.new_list().unwrap();
    let mut state = State::default();
    let mut saw_join = false;
    for kind in [0, 1] {
        for repeat in 0..3 {
            state.reset(pipeline);
            state.set_topology(&list, 4);
            state.set_index_buffer(Some(&IndexView { address: index_ptr as u64, size: 12, format: 42 }));
            state.set_constants(false, 0, &[0, 10], 0);
            let host_pipeline = crate::pipeline::host_pipeline(pipeline).unwrap();
            let before = (list.epoch(), list.title_calls(), state.host_roots);
            assert!(state.prepare_parameter_constants(host_pipeline, kind).is_some());
            assert_eq!(before, (list.epoch(), list.title_calls(), state.host_roots));
            state.depth = 1;
            assert!(state.prepare_parameter_constants(host_pipeline, kind).is_none());
            state.depth = 0;
            state.set_table(false, 0, 256);
            assert!(state.prepare_parameter_constants(host_pipeline, kind).is_none());
            assert!(state.prepare_parameter_constants(host_pipeline, 2).is_none());
            assert!(state.prepare_parameter_constants(host_pipeline, 10).is_none());
            // SAFETY: open list; resources and descriptors retained until execution completes.
            unsafe {
                list.list.RSSetViewports(&[D3D12_VIEWPORT { Width: 5.0, Height: 1.0, MaxDepth: 1.0, ..Default::default() }]);
                list.list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { right: 5, bottom: 1, ..Default::default() }]);
                list.list.OMSetRenderTargets(1, Some(&target), false, None);
                list.list.ClearRenderTargetView(target, &[0.0; 4], None);
            }
            for index in 0..8u32 {
                state.set_constants(false, 0, &[index % 5, 10 + index + repeat * 100], 0);
                assert!(state.execute_indirect(&list, (kind, 32, 1), argument_ptr as u64 + u64::from(index) * 32, None));
                saw_join |= list.indirect_run().as_ref().is_some_and(|(run, held)| run.records > 1 && held.as_ref().is_some_and(|held| held.parameters.is_some()));
                if index == 3 { list.title_call(); }
            }
            if repeat == 0 {
                list.close();
                list.reset();
                assert!(list.indirect_run().is_none());
                continue;
            }
            state.set_index_buffer(Some(&IndexView { address: u64::MAX, size: 12, format: 42 }));
            assert!(!state.execute_indirect(&list, (1, 32, 1), argument_ptr as u64, None));
            assert!(list.indirect_run().as_ref().is_none_or(|(_, held)| held.is_none()));
            state.set_index_buffer(Some(&IndexView { address: index_ptr as u64, size: 12, format: 42 }));
            list.title_call();
            // SAFETY: held draws are flushed; copy the target then restore its state for re-recording.
            unsafe {
                list.list.ResourceBarrier(&[crate::host::transition(&texture, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                let source = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, ..Default::default() };
                let destination = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&readback),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R32_UINT,
                            Width: 5, Height: 1, Depth: 1, RowPitch: 256 },
                    } },
                };
                list.list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
                list.list.ResourceBarrier(&[crate::host::transition(&texture, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            }
            state.set_constants(false, 0, &[0, 99], 0);
            assert!(state.execute_indirect(&list, (kind, 32, 1), argument_ptr as u64, None));
            list.close();
            host.execute(&[&list]);
            list.reset();
            assert!(list.indirect_run().is_none());
            // SAFETY: execution completed; the readback contains five uints.
            let actual = unsafe { std::slice::from_raw_parts(mapped.cast::<u32>(), 5) };
            assert_eq!(actual, [15, 16, 17, 13, 14].map(|value| value + repeat * 100), "kind={kind} repeat={repeat}");
        }
    }
    if crate::indirect::merge::parameters::on() { assert!(saw_join, "the enabled live path must actually batch"); }
    drop(state);
    drop(list);
    crate::object::release(pipeline);
    crate::resource::resource_release(arguments);
    crate::resource::resource_release(indices);
    drop(heap);
    eprintln!("D3D12 live parameter path: enabled={} joined={saw_join}; draw/indexed pixels match across flush, close and reset",
        crate::indirect::merge::parameters::on());
}