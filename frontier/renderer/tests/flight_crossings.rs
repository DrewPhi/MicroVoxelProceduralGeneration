//! Compare the actual WGSL cursor against independent 64-bit rational events.
//! Run explicitly on a GPU. No window, world, or image comparisons required.
use wgpu::{util::DeviceExt, BufferUsages as B};

#[test]
#[ignore = "requires a compute adapter"]
fn wide_crossings() {
    let source = include_str!("../src/bin/volume_fbm/trace.wgsl");
    let function = |name: &str| {
        let start = source.find(name).unwrap();
        &source[start..start + source[start..].find("\n}").unwrap() + 2]
    };
    let src = format!(
        "const PAGED:bool=true; struct Step {{delta:vec3i,t:f32,axis:u32}}\n{}\n{}\n
        const SKY=57344;
        struct View {{origin:vec4i,eye:vec4f}}
        const view=View(vec4i(-112,-24,-112,0),vec4f(12800000.));
        {}\n",
        function("fn advance("),
        function("fn hitFace("),
        function("fn pageEntry(")
    ) + r#"
    @group(0) @binding(0) var<storage,read_write> records:array<vec4u>;
    @compute @workgroup_size(64)
    fn test(@builtin(global_invocation_id) id:vec3u){
        let i=2u*id.x;
        let d=records[i+1u].xyz;
        let edge=vec3i(records[i].xyz);
        var s=advance(edge,d);
        if records[i].w!=0u {
            let sg=select(vec3i(-1),vec3i(1),(vec3u(id.x)&vec3u(1,2,4))!=vec3u(0));
            let corner=select(vec3i(98303,SKY-1,98303),vec3i(-98304,-24576,-98304),sg>vec3i(0));
            let eye=corner-sg*(edge+1);
            s=pageEntry(eye,sg,d);
        }
        records[i]=vec4u(vec3u(s.delta),s.axis);
        records[i+1u].w=dot(vec3u(abs(hitFace(s.delta,d,vec3i(1)))),vec3u(1,2,3));
    }"#;
    let mut records = Vec::new();
    let mut seed = 17u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for i in 0..131072 {
        let mut d = [next() % 4194305, next() % 4194305, next() % 4194305];
        d[i % 3] = 4194304;
        if i % 5 == 0 {
            d[(i + 1) % 3] = 0;
        }
        if i % 7 == 0 {
            d = [2421583; 3];
        }
        let distance = (next() % 12800001) as u64;
        let mut edge = d.map(|v| (distance * v as u64 / 4194304) as u32);
        if i % 4 == 0 {
            edge[(i + 1) % 3] = 32000000;
        }
        if i % 11 == 0 {
            edge[(i + 2) % 3] += 1;
        }
        records.push([edge[0], edge[1], edge[2], 0, d[0], d[1], d[2], 0]);
    }
    // Aim at all eight corners of a world-space page. Entry uses the
    // latest required crossing, in contrast to the first exit above.
    for i in 0..65536 {
        let mut d = [
            next() % 4194304 + 1,
            next() % 4194304 + 1,
            next() % 4194304 + 1,
        ];
        if i % 5 == 0 {
            d = [2421583; 3]
        }
        if d.iter().any(|&v| v < 8192) {
            d = [2421583; 3];
        }
        let distance = next() % 12790000;
        let edge = d.map(|v| (u64::from(distance) * u64::from(v) / 4194304) as u32);

        records.push([edge[0], edge[1], edge[2], 1, d[0], d[1], d[2], 0]);
    }
    let output = run(src, &records, wgpu::Features::empty());
    for (raw, got) in records.into_iter().zip(output) {
        let r = raw.map(u64::from);
        let d = &r[4..7];
        let n = |j: usize| 2 * r[j] + 1;
        let axis = if r[3] == 1 {
            (0..3)
                .min_by(|&a, &b| (n(b) * d[a]).cmp(&(n(a) * d[b])))
                .unwrap()
        } else {
            (0..3)
                .filter(|&j| d[j] > 0)
                .min_by(|&a, &b| (n(a) * d[b]).cmp(&(n(b) * d[a])))
                .unwrap()
        };
        let count = [0, 1, 2].map(|j| ((d[j] * n(axis) + d[axis]) / (2 * d[axis])) as u32);
        let face = (0..3)
            .find(|&j| count[j] > 0 && (2 * count[j] as u64 - 1) * d[axis] == n(axis) * d[j])
            .unwrap();
        assert_eq!(
            (&got[..3], got[3], got[7]),
            (&count[..], axis as u32 + 1, face as u32 + 1),
            "{raw:?}"
        );
    }
}

fn run(src: String, records: &[[u32; 8]], features: wgpu::Features) -> Vec<[u32; 8]> {
    let inst = wgpu::Instance::new(&Default::default());
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        },
        None,
    ))
    .unwrap();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("test"),
        compilation_options: Default::default(),
        cache: None,
    });
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(records),
        usage: B::STORAGE | B::COPY_SRC,
    });
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: input.size(),
        usage: B::COPY_DST | B::MAP_READ,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: input.as_entire_binding(),
        }],
    });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(records.len() as u32 / 64, 1, 1);
    }
    enc.copy_buffer_to_buffer(&input, 0, &output, 0, input.size());
    queue.submit([enc.finish()]);
    output
        .slice(..)
        .map_async(wgpu::MapMode::Read, |v| v.unwrap());
    device.poll(wgpu::Maintain::Wait);
    let bytes = output.slice(..).get_mapped_range();
    bytemuck::cast_slice(&bytes).to_vec()
}

#[path = "../../tools/shell_cursor.rs"]
mod cursor;
#[allow(dead_code)]
#[path = "../../tools/curved_demand.rs"]
mod model;

// Drive the same jump boxes through the GPU and an independent CPU
// traversal. Include near-horizontal rays on both arms of the orbit.
#[test]
#[ignore = "requires GPU f64 and int64"]
fn curved_crossings() {
    use cursor::{Sight, ORIGIN};
    let shell = include_str!("../src/curved_flight.wgsl");
    let src = shell.split("fn shellRank").next().unwrap().to_owned()
        + r#"
    @group(0) @binding(0) var<storage,read_write> records:array<vec4i>;
    @compute @workgroup_size(64)
    fn test(@builtin(global_invocation_id) id:vec3u){
        let i=2u*id.x;
        let a=records[i];
        let b=records[i+1u];
        let r=shellRay(384000-1440,a.xyz);
        let top=2*(BASE_RADIUS+57344)-1;
        var c=shellWall(r,top,false,disc4(r,top));
        if a.w!=0 {
            c=ShellCursor(b.xz,b.y-1440,a.w==2,0.lf,1);
            c=shellAdvance(r,c,vec3i(b.w&1023,(b.w>>10u)&1023,(b.w>>20u)&1023));
        }
        records[i]=vec4i(c.xz.x,c.y+1440,c.xz.y,i32(c.up));
    }"#;
    let mut rows = Vec::new();
    let mut want = Vec::new();
    let mut seed = 71u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    const SKY: i32 = 57344 + 1440;
    for i in 0..1024 {
        let a = if i % 4 == 0 {
            0.
        } else if i % 4 == 1 {
            std::f64::consts::FRAC_PI_4
        } else {
            f64::from(draw()) / 3e9
        };
        let v = if i % 3 != 0 {
            0.0798 + f64::from(draw()) * 1.6e-12
        } else {
            0.087 + f64::from(draw()) * 3.3e-10
        };
        let d =
            [a.cos() * v.cos(), -v.sin(), a.sin() * v.cos()].map(|v| (v * 4194304.).round() as i32);
        let r = Sight::new(d.map(i128::from));
        let wall = i128::from(2 * SKY - 1);
        if r.ray.minimum(wall) >= 0 {
            continue;
        }
        let mut p = r.height(wall, false);
        let mut up = false;
        let result = |p: [i32; 3], up: bool| {
            [
                (p[0] - ORIGIN[0]) as u32,
                p[1] as u32,
                (p[2] - ORIGIN[1]) as u32,
                up as u32,
            ]
        };
        rows.push([d[0] as u32, d[1] as u32, d[2] as u32, 0, 0, 0, 0, 0]);
        want.push(result(p, false));
        if i % 3 != 0 {
            // Place the cursor near closest approach without spending
            // thousands of advances in empty sky.
            let e = model::Event {
                n: -model::EYE * r.ray.v * 4194304 / r.ray.norm - 14680,
                m: 4194304,
            };
            let mut y = SKY;
            if r.ray.minimum(-1) < 0 {
                continue;
            }
            let mut lo = 0;
            while lo < y {
                let mid = lo + (y - lo) / 2;
                if r.ray.sign(e, 2 * i128::from(mid) + 1) > 0 {
                    lo = mid + 1;
                } else {
                    y = mid;
                }
            }
            p = r.lateral(e, y);
        }
        for k in 1..=128 {
            if p[1] < 0 || p[1] >= SKY {
                break;
            }
            let size = if k % 5 == 0 {
                draw() & 7
            } else {
                draw() & 1023
            };
            let span = [size, draw() & 1023, draw() & 1023];
            let [x, y, z, _] = result(p, up);
            rows.push([
                d[0] as u32,
                d[1] as u32,
                d[2] as u32,
                1 + up as u32,
                x,
                y,
                z,
                span[0] + (span[1] << 10) + (span[2] << 20),
            ]);
            let delta = span.map(|s| s as i32);
            let lo = std::array::from_fn(|j| p[j] - delta[j]);
            let hi = std::array::from_fn(|j| p[j] + delta[j]);
            (p, up) = r.advance(p, lo, hi, up);
            want.push(result(p, up));
        }
    }
    let n = rows.len() / 64 * 64;
    assert!(want.iter().any(|p| p[3] == 1));
    let output = run(
        src,
        &rows[..n],
        wgpu::Features::SHADER_INT64 | wgpu::Features::SHADER_F64,
    );
    for (k, got) in output.iter().enumerate() {
        assert_eq!(got[..4], want[k], "event {k} {:?}", rows[k]);
    }
}
