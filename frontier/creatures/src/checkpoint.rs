//! Deterministic controller snapshots. Encode only the mutable degrees of
//! freedom and control memory. The host owns the format version, seed and
//! rig identity. Restore into a **fresh** matching rig, discarding the entire
//! candidate on error. Collection sizes come from the rig, never the file.
use crate::{Drive, Pose, Q, V};
pub type Result<T> = std::result::Result<T, &'static str>;

pub trait Motion {
    fn write_motion(&self, out: &mut Vec<u8>);
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()>;
}

macro_rules! fields {
    ($ty:ty, $($field:ident),+ $(,)?) => {
        $crate::checkpoint::fields!($ty => |_| Ok(()); $($field),+);
    };
    ($ty:ty => $validate:expr; $($field:ident),+ $(,)?) => {
        impl $crate::checkpoint::Motion for $ty {
            fn write_motion(&self,out:&mut Vec<u8>) {
                $($crate::checkpoint::Motion::write_motion(&self.$field,out);)+
            }
            fn read_motion(&mut self,input:&mut &[u8])->$crate::checkpoint::Result<()> {
                $($crate::checkpoint::Motion::read_motion(&mut self.$field,input)?;)+
                ($validate)(self)
            }
        }
    }
}
pub(crate) use fields;

pub fn take<T: Motion + Default>(input: &mut &[u8]) -> Result<T> {
    let mut v = T::default();
    v.read_motion(input)?;
    Ok(v)
}
impl Motion for u8 {
    fn write_motion(&self, out: &mut Vec<u8>) {
        out.push(*self);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        let (&first, tail) = input.split_first().ok_or("short creature record")?;
        *self = first;
        *input = tail;
        Ok(())
    }
}
impl Motion for bool {
    fn write_motion(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = match take::<u8>(input)? {
            0 => false,
            1 => true,
            _ => return Err("invalid creature flag"),
        };
        Ok(())
    }
}
impl Motion for u64 {
    fn write_motion(&self, out: &mut Vec<u8>) {
        out.extend(self.to_le_bytes());
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        let (bytes, tail) = input.split_at_checked(8).ok_or("short creature record")?;
        *self = u64::from_le_bytes(bytes.try_into().unwrap());
        *input = tail;
        Ok(())
    }
}
impl Motion for usize {
    fn write_motion(&self, out: &mut Vec<u8>) {
        (*self as u64).write_motion(out);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = usize::try_from(take::<u64>(input)?).map_err(|_| "invalid creature index")?;
        Ok(())
    }
}
impl Motion for f64 {
    fn write_motion(&self, out: &mut Vec<u8>) {
        self.to_bits().write_motion(out);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = Self::from_bits(take(input)?);
        if !self.is_finite() || self.abs() > 1e10 {
            return Err("invalid creature coordinate");
        }
        Ok(())
    }
}
impl Motion for V {
    fn write_motion(&self, out: &mut Vec<u8>) {
        self.to_array().write_motion(out);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = V::from_array(take(input)?);
        Ok(())
    }
}
impl Motion for Q {
    fn write_motion(&self, out: &mut Vec<u8>) {
        self.to_array().write_motion(out);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = Q::from_array(take(input)?);
        if !self.is_normalized() {
            return Err("invalid creature rotation");
        }
        Ok(())
    }
}
impl<T: Motion + Default> Motion for Option<T> {
    fn write_motion(&self, out: &mut Vec<u8>) {
        self.is_some().write_motion(out);
        if let Some(v) = self {
            v.write_motion(out);
        }
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        *self = if take(input)? {
            Some(take(input)?)
        } else {
            None
        };
        Ok(())
    }
}
impl<T: Motion> Motion for Box<T> {
    fn write_motion(&self, out: &mut Vec<u8>) {
        (**self).write_motion(out);
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        (**self).read_motion(input)
    }
}
impl<T: Motion, const N: usize> Motion for [T; N] {
    fn write_motion(&self, out: &mut Vec<u8>) {
        for v in self {
            v.write_motion(out);
        }
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        for v in self {
            v.read_motion(input)?;
        }
        Ok(())
    }
}
impl<T: Motion> Motion for Vec<T> {
    fn write_motion(&self, out: &mut Vec<u8>) {
        self.len().write_motion(out);
        for v in self {
            v.write_motion(out);
        }
    }
    fn read_motion(&mut self, input: &mut &[u8]) -> Result<()> {
        if take::<usize>(input)? != self.len() {
            return Err("creature topology changed");
        }
        for v in self {
            v.read_motion(input)?;
        }
        Ok(())
    }
}
fields!(Pose, at, orientation);
fields!(Drive, velocity, heading, gaze, enabled);
