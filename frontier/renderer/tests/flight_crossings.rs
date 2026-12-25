//! Compare the actual WGSL cursor against independent wide-integer rational events.
//! Run explicitly on a GPU. No window, world, or image comparisons required.
use wgpu::{util::DeviceExt, BufferUsages as B};

#[test]
#[ignore = "requires a compute adapter"]
fn wide_crossings() {
    check_crossings(false);
    check_crossings(true);
}

fn check_crossings(paged: bool) {
    let range = if paged { 12_800_000 } else { 96_000 };
    let source = include_str!("../src/bin/volume_fbm/trace.wgsl");
    let function = |name: &str| {
        let start = source.find(name).unwrap();
        &source[start..start + source[start..].find("\n}").unwrap() + 2]
    };
    let src = format!(
        "const PAGED:bool={paged}; const GAME_EDITS=true;
        const SKY=57344;
        struct View {{origin:vec4i, eye:vec4f, right:vec4f, cell:vec4i, phase:vec4i}}
        var<private> view:View;
        {}\n{}\n{}\n{}\n",
        &source[source.find("var<private> rayGap").unwrap()..source.find("fn advance(").unwrap()],
        function("fn advance("),
        function("fn hitFace("),
        function("fn pageEntry(")
    ) + r#"
    @group(0) @binding(0) var<storage,read_write> records:array<vec4u>;
    @compute @workgroup_size(64)
    fn test(@builtin(global_invocation_id) id:vec3u){
        let i=3u*id.x;
        let d=records[i+1u].xyz;
        let edge=vec3i(records[i].xyz);
        let sg=select(vec3i(-1),vec3i(1),((vec3u(id.x)&vec3u(1,2,4))!=vec3u(0)) | (d==vec3u(0)));
        view.origin=vec4i(-112,-24,-112,0);
        view.eye.w=select(96000.,12800000.,PAGED);
        view.right.w=f32(SKY);
        view.phase=vec4i(records[i+2u]);
        let first=startRay(d,sg);
        var s=advance(edge,d);
        if records[i].w!=0u {
            let corner=select(vec3i(98303,SKY-1,98303),vec3i(-98304,-24576,-98304),sg>vec3i(0));
            let eye=corner-sg*(edge+1);
            s=pageEntry(eye,sg,d);
        }
        records[i]=vec4u(vec3u(s.delta),s.axis);
        records[i+1u]=vec4u(vec3u(first),dot(vec3u(abs(hitFace(s.delta,d,sg))),vec3u(1,2,3)));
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
        let distance = (next() % (range + 1)) as u64;
        let mut edge = d.map(|v| (distance * v as u64 / 4194304) as u32);
        if i % 4 == 0 {
            edge[(i + 1) % 3] = 32000000;
        }
        if i % 11 == 0 {
            edge[(i + 2) % 3] += 1;
        }
        records.push([
            edge[0], edge[1], edge[2], 0, d[0], d[1], d[2], 0, 0, 0, 0, 0,
        ]);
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
        let distance = next() % (range - 1024);
        let edge = d.map(|v| (u64::from(distance) * u64::from(v) / 4194304) as u32);

        records.push([
            edge[0], edge[1], edge[2], 1, d[0], d[1], d[2], 0, 0, 0, 0, 0,
        ]);
    }
    const Q: u32 = 1 << 19;
    for (i, row) in records.iter_mut().enumerate() {
        let phase = match i % 7 {
            0 => [Q / 2; 3], // Original centre-origin controls, including ties
            1 => [0; 3],     // Rays on voxel planes in every octant
            2 => [0, 1, Q - 1],
            _ => [next() % Q, next() % Q, next() % Q],
        };
        row[8..11].copy_from_slice(&phase);
    }
    let output = run(src, &records, wgpu::Features::empty());
    for (i, (raw, got)) in records.into_iter().zip(output).enumerate() {
        let r = raw.map(u128::from);
        let d = &r[4..7];
        let unit = u128::from(Q);
        let gap = [0, 1, 2].map(|j| {
            let backwards = i & (1 << j) == 0 && d[j] != 0;
            let f = r[8 + j];
            assert_eq!(got[4 + j], if backwards && f == 0 { u32::MAX } else { 0 });
            if backwards && f != 0 {
                f
            } else {
                unit - f
            }
        });
        let n = |j: usize| unit * r[j] + gap[j];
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
        let count = [0, 1, 2]
            .map(|j| ((d[j] * n(axis) + (unit - gap[j]) * d[axis]) / (unit * d[axis])) as u32);
        let face = (0..3)
            .find(|&j| {
                count[j] > 0
                    && (unit * u128::from(count[j] - 1) + gap[j]) * d[axis] == n(axis) * d[j]
            })
            .unwrap();
        assert_eq!(
            (&got[..3], got[3], got[7]),
            (&count[..], axis as u32 + 1, face as u32 + 1),
            "{raw:?}"
        );
    }
}

fn run<const N: usize>(src: String, records: &[[u32; N]], features: wgpu::Features) -> Vec<[u32; N]>
where
    [u32; N]: bytemuck::Pod,
{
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
        let r=shellRay(384000-1440,vec3i(262144),a.xyz);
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
// For an independent exact oracle, choose Q22 directions with a common
// factor. Removing it leaves enough room in i128 for full Q19 origins,
// the radial quadratic and exact floor/ceiling square roots.
#[test]
#[ignore = "requires GPU f64 and int64"]
fn curved_fractional_origins() {
    const R: i128 = 101937440;
    const Q: i128 = 1 << 19;
    const FACTOR: i128 = 1 << 15;
    const WALL: i128 = 2 * (R + 57344) - 1;
    let shell = include_str!("../src/curved_flight.wgsl");
    let src = shell.split("fn shellRank").next().unwrap().to_owned()
        + r#"
    @group(0) @binding(0) var<storage,read_write> records:array<vec4i>;
    @compute @workgroup_size(64)
    fn test(@builtin(global_invocation_id) id:vec3u){
        let i=2u*id.x;
        let a=records[i];
        let b=records[i+1u];
        let r=shellRay(a.w,b.xyz,a.xyz);
        let wall=2*(BASE_RADIUS+57344)-1;
        let disc=disc4(r,wall);
        var c:ShellCursor;
        if b.w>0 {
            let n=SHELL_Q*i64(b.w)-i64(r.phase.x);
            c=shellLateral(r,Border(n,r.dx.x,1));
        } else if disc>0.lf {
            c=shellWall(r,wall,(id.x&1u)!=0u,disc);
        } else {
            c=shellTurn(r);
        }
        records[i]=vec4i(c.xz.x,c.y,c.xz.y,i32(c.up));
    }"#;
    let mut seed = 1981u32;
    let mut draw = |n: i128| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        i128::from(seed >> 5) % n
    };
    let mut rows = Vec::new();
    let mut want = Vec::new();
    for i in 0..65536 {
        let [x, v, z] = [draw(127) + 1, draw(32) + 1, draw(128)];
        let flip = i & 8 != 0;
        let eye = 57344 + draw(450000);
        let [fx, fy, fz] = match i % 7 {
            0 => [0; 3],
            1 => [1, Q - 1, 0],
            _ => [draw(Q), draw(Q), draw(Q)],
        };
        let k = if i % 3 == 0 {
            1 + draw(3 * FACTOR * x)
        } else {
            0
        };
        rows.push([
            ((if flip { -x } else { x }) * FACTOR) as u32,
            (-v * FACTOR) as u32,
            (z * FACTOR) as u32,
            eye as u32,
            fx as u32,
            fy as u32,
            fz as u32,
            k as u32,
        ]);
        let phase = if flip { (-fx).rem_euclid(Q) } else { fx };
        let rho = (R + eye) * Q + fy - Q / 2;
        let norm = x * x + v * v + z * z;
        let disc = norm * (WALL * Q).pow(2) - 4 * rho * rho * (norm - v * v);
        let [a, y, b, up] = if k > 0 {
            let n = k * Q - phase;
            let sq = (rho * x - v * n).pow(2) + (x * n).pow(2) + (z * n).pow(2);
            let rising = norm * n >= rho * v * x;
            let unit = Q * x;
            let radial = ((4 * sq).isqrt() + unit) / (2 * unit);
            let on_wall = ((2 * radial - 1) * unit).pow(2) == 4 * sq;
            [
                k,
                radial - R - i128::from(on_wall && !rising),
                (z * n + fz * x) / unit,
                i128::from(rising),
            ]
        } else if disc <= 0 {
            let sq = rho * rho * (norm - v * v) / norm;
            let at = |d, f| (rho * v * d + f * norm) / (Q * norm);
            [
                at(x, phase),
                ((4 * sq).isqrt() + Q) / (2 * Q) - R,
                at(z, fz),
                1,
            ]
        } else {
            let rising = i & 1 != 0;
            let at = |d: i128, f| {
                let radicand = disc * d * d;
                let root = radicand.isqrt();
                let signed = if rising {
                    root
                } else {
                    -root - i128::from(root * root < radicand)
                };
                (2 * (rho * v * d + f * norm) + signed) / (2 * norm * Q)
            };
            [
                at(x, phase),
                57343 + i128::from(rising),
                at(z, fz),
                i128::from(rising),
            ]
        };
        want.push([a, y, b, up].map(|x| x as u32));
    }
    let got = run(
        src,
        &rows,
        wgpu::Features::SHADER_INT64 | wgpu::Features::SHADER_F64,
    );
    for (i, r) in got.iter().enumerate() {
        assert_eq!(r[..4], want[i], "event {i} {:?}", rows[i]);
    }
}
