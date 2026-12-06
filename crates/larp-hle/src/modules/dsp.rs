//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Commands complete when submitted here.
//!
//! Mono 1024-sample convolution streams are computed on the CPU using
//! partitioned frequency-domain convolution with a 2048-point radix-2 FFT.
//! Unsupported stream kinds, channel counts, or block sizes output silence.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::{Ordering, fence};
use std::sync::{Mutex, OnceLock};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

const BLOCK_SIZE: usize = 1024;
const FFT_SIZE: usize = 2048;
const HALF_BINS: usize = 1024;
const FFT_LOG2: u32 = 11;
const IR_SENTINEL: u32 = 0xFFFF_ACE1;
const IFFT_SCALE: f32 = 2.0 / (FFT_SIZE as f32);

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Complex {
    re: f32,
    im: f32,
}

impl Complex {
    const ZERO: Self = Self { re: 0.0, im: 0.0 };

    #[inline]
    fn conj(self) -> Self {
        Self {
            re: self.re,
            im: -self.im,
        }
    }

    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self {
            re: self.re * rhs.re - self.im * rhs.im,
            im: self.re * rhs.im + self.im * rhs.re,
        }
    }

    #[inline]
    fn mul_add_to(&self, rhs: Self, acc: &mut Self) {
        acc.re += self.re * rhs.re - self.im * rhs.im;
        acc.im += self.re * rhs.im + self.im * rhs.re;
    }
}

struct FftPlan {
    /// The full 2048-point transform's (the tests' reference).
    #[cfg_attr(not(test), allow(dead_code))]
    bit_rev: [u16; FFT_SIZE],
    /// Bit reversal of a half-size (1024-point) transform.
    bit_rev_half: [u16; HALF_BINS],
    fwd_twiddles: Vec<Complex>,
    inv_twiddles: Vec<Complex>,
}

static FFT_PLAN: OnceLock<FftPlan> = OnceLock::new();

fn fft_plan() -> &'static FftPlan {
    FFT_PLAN.get_or_init(|| {
        let mut bit_rev = [0u16; FFT_SIZE];
        let shift = u16::BITS - FFT_LOG2;
        for i in 0..FFT_SIZE {
            bit_rev[i] = (i as u16).reverse_bits() >> shift;
        }
        let mut bit_rev_half = [0u16; HALF_BINS];
        for (i, r) in bit_rev_half.iter_mut().enumerate() {
            *r = (i as u16).reverse_bits() >> (shift + 1);
        }
        let mut fwd_twiddles = Vec::with_capacity(FFT_SIZE - 1);
        let mut inv_twiddles = Vec::with_capacity(FFT_SIZE - 1);
        for stage in 0..FFT_LOG2 {
            let half = 1usize << stage;
            let len = (half << 1) as f64;
            for k in 0..half {
                let angle = 2.0 * std::f64::consts::PI * (k as f64) / len;
                let (sin, cos) = angle.sin_cos();
                fwd_twiddles.push(Complex {
                    re: cos as f32,
                    im: -sin as f32,
                });
                inv_twiddles.push(Complex {
                    re: cos as f32,
                    im: sin as f32,
                });
            }
        }
        FftPlan {
            bit_rev,
            bit_rev_half,
            fwd_twiddles,
            inv_twiddles,
        }
    })
}

/// In-place radix-2 DIT FFT (unnormalized for both forward and inverse).
#[cfg(test)]
fn fft(buf: &mut [Complex; FFT_SIZE], inverse: bool) {
    fft_n(&mut buf[..], &fft_plan().bit_rev, inverse);
}

/// In-place radix-2 DIT FFT of `buf.len()` points (2048 or 1024), with that
/// size's bit reversal (unnormalized for both forward and inverse).
fn fft_n(buf: &mut [Complex], bit_rev: &[u16], inverse: bool) {
    let plan = fft_plan();
    let size = buf.len();
    debug_assert_eq!(bit_rev.len(), size);
    for i in 0..size {
        let j = bit_rev[i] as usize;
        if i < j {
            buf.swap(i, j);
        }
    }
    let twiddles_all = if inverse {
        &plan.inv_twiddles
    } else {
        &plan.fwd_twiddles
    };
    let mut half = 1usize;
    while half < size {
        let twiddles = &twiddles_all[(half - 1)..(half - 1 + half)];
        for block in buf.chunks_exact_mut(half << 1) {
            let (lo, hi) = block.split_at_mut(half);
            for ((u, v), w) in lo.iter_mut().zip(hi.iter_mut()).zip(twiddles) {
                let t = v.mul(*w);
                let a = *u;
                *u = Complex {
                    re: a.re + t.re,
                    im: a.im + t.im,
                };
                *v = Complex {
                    re: a.re - t.re,
                    im: a.im - t.im,
                };
            }
        }
        half <<= 1;
    }
}

/// `acc[b] += x[b] * h[b]` for every bin (Ice Grammy's laptop: with AVX2 and FMA
/// where the processor has them, found once).
fn mac(acc: &mut [Complex], x: &[Complex], h: &[Complex]) {
    #[cfg(target_arch = "x86_64")]
    {
        static FAST: OnceLock<bool> = OnceLock::new();
        if *FAST.get_or_init(|| is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")) {
            // SAFETY: the processor has AVX2 and FMA.
            unsafe { mac_avx2(acc, x, h) };
            return;
        }
    }
    mac_plain(acc, x, h);
}

#[inline(always)]
fn mac_plain(acc: &mut [Complex], x: &[Complex], h: &[Complex]) {
    for ((a, x), h) in acc.iter_mut().zip(x).zip(h) {
        x.mul_add_to(*h, a);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn mac_avx2(acc: &mut [Complex], x: &[Complex], h: &[Complex]) {
    use std::arch::x86_64::*;
    let n = acc.len().min(x.len()).min(h.len());
    let quads = n / 4;
    let (pa, px, ph) = (acc.as_mut_ptr().cast::<f32>(), x.as_ptr().cast::<f32>(), h.as_ptr().cast::<f32>());
    // SAFETY: 4 bins (8 floats) at a time within `n` bins of each slice;
    // `Complex` is two f32 (re, im) in order.
    unsafe {
        for q in 0..quads {
            let o = q * 8;
            let xv = _mm256_loadu_ps(px.add(o));
            let hv = _mm256_loadu_ps(ph.add(o));
            let av = _mm256_loadu_ps(pa.add(o));
            // (xr hr - xi hi, xr hi + xi hr)
            let h_re = _mm256_moveldup_ps(hv);
            let h_im = _mm256_movehdup_ps(hv);
            let x_sw = _mm256_permute_ps(xv, 0b10_11_00_01);
            let t = _mm256_mul_ps(x_sw, h_im);
            let prod = _mm256_fmaddsub_ps(xv, h_re, t);
            _mm256_storeu_ps(pa.add(o), _mm256_add_ps(av, prod));
        }
    }
    mac_plain(&mut acc[quads * 4..n], &x[quads * 4..n], &h[quads * 4..n]);
}

struct ConvolutionState {
    ir_partitions: Vec<Complex>,
    num_partitions: usize,
    ring: Vec<Complex>,
    ring_head: usize,
    fft_buf: Box<[Complex; FFT_SIZE]>,
    /// The half-size transforms' buffer.
    half: Box<[Complex; HALF_BINS]>,
}

impl ConvolutionState {
    /// Parses a partitioned frequency-domain IR for mono 1024-sample convolution.
    fn from_desc(desc: &StreamDesc) -> Option<Self> {
        let (kind, frames, channels, ir_floats, ir) =
            (desc.kind, desc.frames, desc.channels, desc.ir_floats, desc.ir);
        if kind != CONVOLUTION || channels != 1 || frames != BLOCK_SIZE as u32 || ir.is_null() {
            return None;
        }
        let mut num_partitions = (ir_floats as usize) / FFT_SIZE;
        if num_partitions == 0 {
            return None;
        }
        // SAFETY: `ir` is non-null and the title provides at least `ir_floats` f32 values.
        let ir_slice = unsafe { std::slice::from_raw_parts(ir, num_partitions * FFT_SIZE) };
        if ir_slice[(num_partitions - 1) * FFT_SIZE].to_bits() == IR_SENTINEL {
            num_partitions -= 1;
        }
        if num_partitions == 0 {
            return None;
        }
        let mut ir_partitions = Vec::with_capacity(num_partitions * HALF_BINS);
        for p in 0..num_partitions {
            let part = &ir_slice[p * FFT_SIZE..(p + 1) * FFT_SIZE];
            for b in 0..HALF_BINS {
                ir_partitions.push(Complex {
                    re: part[2 * b],
                    im: part[2 * b + 1],
                });
            }
        }
        Some(Self {
            ir_partitions,
            num_partitions,
            ring: vec![Complex::ZERO; num_partitions * HALF_BINS],
            ring_head: 0,
            fft_buf: Box::new([Complex::ZERO; FFT_SIZE]),
            half: Box::new([Complex::ZERO; HALF_BINS]),
        })
    }

    /// Ice Grammy's laptop: the 2048-point transforms of real signals done as
    /// 1024-point complex ones (even samples as real parts, odd as
    /// imaginary) plus a split pass: half the work, the same bins.
    fn process(&mut self, input: &[f32], output: &mut [f32], gains: [f32; 2]) {
        let plan = fft_plan();
        // W^k = e^{-2 pi i k / 2048}, k < 1024: the last stage's twiddles.
        let fwd_w = &plan.fwd_twiddles[HALF_BINS - 1..HALF_BINS - 1 + HALF_BINS];
        let inv_w = &plan.inv_twiddles[HALF_BINS - 1..HALF_BINS - 1 + HALF_BINS];
        let z = &mut self.half[..];
        // The block, zero padded to 2048: 1024 samples, 512 pairs.
        for (n, c) in z[..BLOCK_SIZE / 2].iter_mut().enumerate() {
            *c = Complex {
                re: input[2 * n],
                im: input[2 * n + 1],
            };
        }
        z[BLOCK_SIZE / 2..].fill(Complex::ZERO);
        fft_n(z, &plan.bit_rev_half, false);

        // X[k] = E[k] + W^k O[k], E = (Z[k] + conj Z[-k]) / 2,
        // O = (Z[k] - conj Z[-k]) / 2i, straight into the ring.
        let head_offset = self.ring_head * HALF_BINS;
        let spectrum = &mut self.ring[head_offset..head_offset + HALF_BINS];
        for k in 0..HALF_BINS {
            let a = z[k];
            let b = z[(HALF_BINS - k) % HALF_BINS].conj();
            let e = Complex {
                re: 0.5 * (a.re + b.re),
                im: 0.5 * (a.im + b.im),
            };
            let o = Complex {
                re: 0.5 * (a.im - b.im),
                im: -0.5 * (a.re - b.re),
            };
            let t = o.mul(fwd_w[k]);
            spectrum[k] = Complex {
                re: e.re + t.re,
                im: e.im + t.im,
            };
        }

        self.fft_buf[..HALF_BINS].fill(Complex::ZERO);
        for k in 0..self.num_partitions {
            let slot = (self.ring_head + self.num_partitions - k) % self.num_partitions;
            let x_part = &self.ring[slot * HALF_BINS..(slot + 1) * HALF_BINS];
            let ir_part = &self.ir_partitions[k * HALF_BINS..(k + 1) * HALF_BINS];
            mac(&mut self.fft_buf[..HALF_BINS], x_part, ir_part);
        }

        self.ring_head = (self.ring_head + 1) % self.num_partitions;

        // The inverse of the Hermitian spectrum these bins make (bin 1024
        // zero; bin 0's imaginary part gives only imaginary output, which
        // was never read): Z[k] = E'[k] + i O'[k], E' = Y[k] + conj Y[1024-k],
        // O' = (Y[k] - conj Y[1024-k]) e^{2 pi i k / 2048}; its 1024-point
        // inverse holds output 2n as real part and 2n + 1 as imaginary.
        let y = &self.fft_buf[..HALF_BINS];
        let z = &mut self.half[..];
        for k in 0..HALF_BINS {
            let a = if k == 0 { Complex { re: y[0].re, im: 0.0 } } else { y[k] };
            let b = if k == 0 { Complex::ZERO } else { y[HALF_BINS - k].conj() };
            let e = Complex {
                re: a.re + b.re,
                im: a.im + b.im,
            };
            let o = Complex {
                re: a.re - b.re,
                im: a.im - b.im,
            }
            .mul(inv_w[k]);
            z[k] = Complex {
                re: e.re - o.im,
                im: e.im + o.re,
            };
        }
        fft_n(z, &plan.bit_rev_half, true);

        let gain_start = gains[0];
        let gain_step = (gains[1] - gains[0]) / (BLOCK_SIZE as f32);
        for i in 0..BLOCK_SIZE {
            let gain = gain_start + gain_step * (i as f32);
            let c = z[(BLOCK_SIZE + i) / 2];
            let sample = if i % 2 == 0 { c.re } else { c.im };
            output[i] = sample * IFFT_SCALE * gain;
        }
    }
}

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    status: Box<Status>,
    convolution: Option<ConvolutionState>,
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let new = Box::new(Stream {
        dsp,
        frames: desc.frames,
        channels: desc.channels,
        status: Box::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        }),
        convolution: ConvolutionState::from_desc(desc),
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(&*new.status);
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Processes one block and publishes completion: mono 1024-sample convolution
/// runs on the CPU; unsupported modes write silence.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (stream, command) = unsafe { (&mut *stream, &*command) };
    if !command.output.is_null() {
        if let Some(conv) = stream.convolution.as_mut()
            && !command.input.is_null()
        {
            // SAFETY: mono 1024-sample convolution stream; title provides one
            // `BLOCK_SIZE` input block and one `BLOCK_SIZE` output block.
            let (input, output) = unsafe {
                (
                    std::slice::from_raw_parts(command.input, BLOCK_SIZE),
                    std::slice::from_raw_parts_mut(command.output, BLOCK_SIZE),
                )
            };
            conv.process(input, output, command.gains);
        } else {
            let samples = (stream.frames * stream.channels) as usize;
            // SAFETY: the title's output buffer holds one block of the stream.
            unsafe { std::ptr::write_bytes(command.output, 0, samples) };
        }
    }
    let status = &mut *stream.status;
    let next = status.submitted.wrapping_add(1);
    // SAFETY: the status block is read by title code on other threads; the
    // release fence ensures output samples are visible before `completed`.
    unsafe {
        std::ptr::write_volatile(&mut status.submitted, next);
        std::ptr::write_volatile(&mut status.result, S_OK);
        fence(Ordering::Release);
        std::ptr::write_volatile(&mut status.completed, next);
    }
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    S_OK
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_desc(kind: u32, frames: u32, channels: u32, ir: &[f32]) -> StreamDesc {
        StreamDesc {
            kind,
            options: 0,
            frames,
            channels,
            ir_floats: ir.len() as u32,
            ir: if ir.is_empty() {
                std::ptr::null()
            } else {
                ir.as_ptr()
            },
        }
    }

    /// The half-size transforms give what the full 2048-point ones gave
    /// (the convolution before Ice Grammy's laptop change, kept here as reference).
    #[test]
    fn half_size_matches_full_transform() {
        let mut seed = 3u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0 - 0.5
        };
        let ir: Vec<f32> = (0..5 * FFT_SIZE).map(|_| rnd() * 0.1).collect();
        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::from_desc(&desc).unwrap();
        let parts = conv.num_partitions;
        let irp = conv.ir_partitions.clone();
        let mut ring = vec![Complex::ZERO; parts * HALF_BINS];
        let mut head = 0;
        let mut buf = Box::new([Complex::ZERO; FFT_SIZE]);
        let mut worst = 0f32;
        for block in 0..9 {
            let input: Vec<f32> = (0..BLOCK_SIZE).map(|_| rnd()).collect();
            let gains = [0.5 + block as f32 * 0.1, 0.9];
            let mut output = vec![0.0f32; BLOCK_SIZE];
            conv.process(&input, &mut output, gains);
            // Reference: the full-size algorithm.
            for i in 0..FFT_SIZE {
                buf[i] = Complex { re: if i < BLOCK_SIZE { input[i] } else { 0.0 }, im: 0.0 };
            }
            fft(&mut buf, false);
            ring[head * HALF_BINS..(head + 1) * HALF_BINS].copy_from_slice(&buf[..HALF_BINS]);
            buf[..HALF_BINS].fill(Complex::ZERO);
            for k in 0..parts {
                let slot = (head + parts - k) % parts;
                for b in 0..HALF_BINS {
                    ring[slot * HALF_BINS + b].mul_add_to(irp[k * HALF_BINS + b], &mut buf[b]);
                }
            }
            head = (head + 1) % parts;
            buf[HALF_BINS] = Complex::ZERO;
            for b in 1..HALF_BINS {
                buf[FFT_SIZE - b] = buf[b].conj();
            }
            fft(&mut buf, true);
            let step = (gains[1] - gains[0]) / BLOCK_SIZE as f32;
            for i in 0..BLOCK_SIZE {
                let want = buf[BLOCK_SIZE + i].re * IFFT_SCALE * (gains[0] + step * i as f32);
                worst = worst.max((output[i] - want).abs());
            }
        }
        assert!(worst < 1e-4, "largest difference {worst}");
    }

    /// Ice Grammy's laptop: convolution speed and a checksum of its output, to
    /// compare builds and changes
    /// (`cargo test --release -p larp-hle bench_convolution -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn bench_convolution() {
        let mut seed = 7u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0 - 0.5
        };
        let ir: Vec<f32> = (0..48 * FFT_SIZE).map(|_| rnd() * 0.01).collect();
        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::from_desc(&desc).unwrap();
        let input: Vec<f32> = (0..BLOCK_SIZE).map(|_| rnd()).collect();
        let mut output = vec![0.0f32; BLOCK_SIZE];
        let mut sum = 0.0f64;
        for _ in 0..64 {
            conv.process(&input, &mut output, [1.0, 1.0]);
            sum += output.iter().map(|&x| f64::from(x).abs()).sum::<f64>();
        }
        let mut best = f64::MAX;
        for _ in 0..7 {
            let t = std::time::Instant::now();
            for _ in 0..200 {
                conv.process(std::hint::black_box(&input), &mut output, [1.0, 1.0]);
            }
            best = best.min(t.elapsed().as_secs_f64());
        }
        println!("convolution (48 partitions): {:.2} us per block, checksum {sum:.4}", best * 1e6 / 200.0);
        let mut buf = Box::new([Complex::ZERO; FFT_SIZE]);
        let t = std::time::Instant::now();
        for _ in 0..2000 {
            fft(std::hint::black_box(&mut buf), false);
        }
        println!("fft 2048: {:.2} us", t.elapsed().as_secs_f64() * 1e6 / 2000.0);
    }

    #[test]
    fn convolution_bin_scale_and_gain_ramp() {
        let mut ir = vec![0.0f32; FFT_SIZE];
        ir[2 * 4] = 1.0;

        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::from_desc(&desc).expect("mono 1024 convolution");

        let mut input = vec![0.0f32; BLOCK_SIZE];
        input[0] = 1.0;
        let mut output = vec![0.0f32; BLOCK_SIZE];

        conv.process(&input, &mut output, [0.25, 0.75]);

        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let gain = 0.25 + 0.5 * (i as f32 / BLOCK_SIZE as f32);
            let expected =
                2.0 * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos()
                    * IFFT_SCALE
                    * gain;
            assert!(
                (sample - expected).abs() < 1e-5,
                "sample {i}: got {sample}, expected {expected}"
            );
        }
    }

    #[test]
    fn ir_sentinel_skips_final_partition() {
        let mut ir = vec![0.0f32; 2 * FFT_SIZE];
        ir[FFT_SIZE] = f32::from_bits(IR_SENTINEL);
        ir[FFT_SIZE + 2 * 4] = 1.0;

        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::from_desc(&desc).expect("1 valid partition remains");
        assert_eq!(conv.num_partitions, 1);

        let mut impulse = vec![0.0f32; BLOCK_SIZE];
        impulse[0] = 1.0;
        let zeros = vec![0.0f32; BLOCK_SIZE];
        let mut output = vec![1.0f32; BLOCK_SIZE];

        conv.process(&impulse, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));

        conv.process(&zeros, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));

        let mut only_sentinel = vec![0.0f32; FFT_SIZE];
        only_sentinel[0] = f32::from_bits(IR_SENTINEL);
        let empty_desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &only_sentinel);
        assert!(ConvolutionState::from_desc(&empty_desc).is_none());
    }

    #[test]
    fn spectrum_ring_delays_by_partition() {
        let mut ir = vec![0.0f32; 2 * FFT_SIZE];
        ir[FFT_SIZE + 2 * 4] = 1.0;

        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::from_desc(&desc).expect("2-partition convolution");

        let mut impulse = vec![0.0f32; BLOCK_SIZE];
        impulse[0] = 1.0;
        let zeros = vec![0.0f32; BLOCK_SIZE];
        let mut output = vec![0.0f32; BLOCK_SIZE];

        conv.process(&impulse, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));

        conv.process(&zeros, &mut output, [1.0, 1.0]);
        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let expected =
                2.0 * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos() * IFFT_SCALE;
            assert!(
                (sample - expected).abs() < 1e-5,
                "delayed sample {i}: got {sample}, expected {expected}"
            );
        }

        conv.process(&zeros, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));
    }

    #[test]
    fn unsupported_modes_output_silence_and_publish_completion() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        let hr = XDspConnectWithMaximumStreamLimit(
            dsp_mem.as_mut_ptr().cast(),
            dsp_mem.len() as u32,
            1,
            4,
            2,
            &mut dsp,
        );
        assert_eq!(hr, S_OK);
        assert!(!dsp.is_null());

        for (kind, channels) in [(CONVOLUTION, 2), (2, 1)] {
            let desc = make_desc(kind, BLOCK_SIZE as u32, channels, &[]);
            let mut status_ptr = std::ptr::null();
            let mut stream = std::ptr::null_mut();
            assert_eq!(
                XDspActivate(dsp, &desc, &mut status_ptr, &mut stream),
                S_OK
            );
            assert!(!status_ptr.is_null());
            assert!(!stream.is_null());

            let samples = BLOCK_SIZE * channels as usize;
            let input = vec![1.0f32; samples];
            let mut output = vec![1.0f32; samples];
            let cmd = Command {
                gains: [1.0, 1.0],
                input: input.as_ptr(),
                output: output.as_mut_ptr(),
                reserved: 0,
            };
            let mut ticket = 0u32;
            assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
            assert_eq!(ticket, 1);
            assert!(output.iter().all(|&s| s == 0.0));

            // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
            let status = unsafe { &*status_ptr };
            assert_eq!(status.submitted, 1);
            assert_eq!(status.completed, 1);
            assert_eq!(status.result, S_OK);

            assert_eq!(XDspDeactivate(stream), S_OK);
        }

        assert_eq!(XDspDisconnect(dsp), S_OK);
    }
}
