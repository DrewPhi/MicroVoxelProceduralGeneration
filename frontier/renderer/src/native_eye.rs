use frontier_world::highlands;
use glam::IVec3;

// Keep the integer address independent of f32 world-coordinate precision.
// The low part is a Q19 fraction measured from the lower voxel corner.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct NativeEye {
    pub(crate) cell: [i32; 4],
    pub(crate) phase: [i32; 4],
}

impl NativeEye {
    pub(crate) const SCALE: i32 = 1 << 19;

    pub(crate) fn from_meters(position: glam::DVec3) -> Self {
        let p = position * 16.;
        let lo = p.floor();
        let cell = lo.as_ivec3() - IVec3::Y * highlands::DATUM;
        // Preserve the half-open cell even within one quantum of a face.
        // Zero uniquely identifies an exact plane for negative-going rays.
        let phase = (p - lo).to_array().map(|x| {
            if x == 0. {
                0
            } else {
                ((x * f64::from(Self::SCALE)).round() as i32).clamp(1, Self::SCALE - 1)
            }
        });
        Self {
            cell: cell.extend(0).to_array(),
            phase: IVec3::from_array(phase).extend(0).to_array(),
        }
    }
}
