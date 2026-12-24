use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

fn probe_cpal() -> Result<(), Box<dyn std::error::Error>> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no default CPAL output device")?;
    println!("cpal.device: {}", device.name()?);

    let supports_48k_f32_stereo = device
        .supported_output_configs()?
        .any(|c| {
            c.channels() == 2
                && c.sample_format() == cpal::SampleFormat::F32
                && c.min_sample_rate().0 <= 48_000
                && c.max_sample_rate().0 >= 48_000
        });
    println!("cpal.supports_48k_f32_stereo: {supports_48k_f32_stereo}");

    let config = cpal::StreamConfig {
        channels: 2,
        sample_rate: cpal::SampleRate(48_000),
        buffer_size: cpal::BufferSize::Default,
    };

    let callbacks = Arc::new(AtomicU64::new(0));
    let monotonic = Arc::new(AtomicBool::new(true));
    let prev_ts = Arc::new(Mutex::new(None::<cpal::OutputStreamTimestamp>));
    let lead_ns_sum = Arc::new(AtomicU64::new(0));

    let cb_count = callbacks.clone();
    let mono_flag = monotonic.clone();
    let prev_ts_ref = prev_ts.clone();
    let lead_sum = lead_ns_sum.clone();

    let stream = device.build_output_stream(
        &config,
        move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
            data.fill(0.0);
            let ts = info.timestamp();
            let mut prev_guard = prev_ts_ref.lock().unwrap();
            if let Some(prev) = *prev_guard {
                if ts.playback.duration_since(&prev.playback).is_none()
                    || ts.callback.duration_since(&prev.callback).is_none()
                {
                    mono_flag.store(false, Ordering::Relaxed);
                }
            }
            *prev_guard = Some(ts);
            if let Some(lead) = ts.playback.duration_since(&ts.callback) {
                lead_sum.fetch_add(lead.as_nanos() as u64, Ordering::Relaxed);
            }
            cb_count.fetch_add(1, Ordering::Relaxed);
        },
        |err| eprintln!("cpal stream error: {err}"),
        None,
    )?;

    stream.play()?;
    std::thread::sleep(Duration::from_millis(180));
    drop(stream);

    let count = callbacks.load(Ordering::Relaxed);
    let avg_lead_ms = if count > 0 {
        (lead_ns_sum.load(Ordering::Relaxed) as f64 / count as f64) / 1_000_000.0
    } else {
        0.0
    };
    println!(
        "cpal.callbacks: {count}, timestamp_monotonic: {}, avg_playback_lead_ms: {avg_lead_ms:.3}",
        monotonic.load(Ordering::Relaxed)
    );
    Ok(())
}

#[derive(Default)]
struct SinkStats {
    count: u64,
    first_pts_ms: Option<u64>,
    last_pts_ms: Option<u64>,
    first_running_ms: Option<u64>,
    last_running_ms: Option<u64>,
    copy_ns_total: u64,
    copy_ns_max: u64,
    bytes_total: u64,
}

fn attach_appsink_stats(sink: &gst_app::AppSink, stats: Arc<Mutex<SinkStats>>) {
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |s| {
                let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let buf = sample.buffer().ok_or(gst::FlowError::Error)?;
                let pts = buf.pts().map(|t| t.mseconds());
                let running = buf.pts().and_then(|t| {
                    sample
                        .segment()
                        .and_then(|seg| seg.downcast_ref::<gst::format::Time>())
                        .and_then(|seg| seg.to_running_time(t))
                        .map(|rt| rt.mseconds())
                });

                let t0 = Instant::now();
                let map = buf.map_readable().map_err(|_| gst::FlowError::Error)?;
                let copy = map.as_slice().to_vec();
                let elapsed_ns = t0.elapsed().as_nanos() as u64;

                let mut st = stats.lock().unwrap();
                st.count += 1;
                if st.first_pts_ms.is_none() {
                    st.first_pts_ms = pts;
                }
                st.last_pts_ms = pts;
                if st.first_running_ms.is_none() {
                    st.first_running_ms = running;
                }
                st.last_running_ms = running;
                st.copy_ns_total += elapsed_ns;
                st.copy_ns_max = st.copy_ns_max.max(elapsed_ns);
                st.bytes_total += copy.len() as u64;
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
}

fn probe_gstreamer(clip_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    gst::init()?;
    let pipeline = gst::Pipeline::new();
    let src = gst::ElementFactory::make("filesrc")
        .property("location", clip_path.to_str().ok_or("invalid path")?)
        .build()?;
    let decodebin = gst::ElementFactory::make("decodebin").build()?;

    let a_queue = gst::ElementFactory::make("queue").build()?;
    let a_conv = gst::ElementFactory::make("audioconvert").build()?;
    let a_resamp = gst::ElementFactory::make("audioresample").build()?;
    let a_caps = gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("rate", 48_000i32)
        .field("channels", 2i32)
        .build();
    let a_sink = gst_app::AppSink::builder().caps(&a_caps).sync(false).build();

    let v_queue = gst::ElementFactory::make("queue").build()?;
    let v_conv = gst::ElementFactory::make("videoconvert").build()?;
    let v_caps = gst::Caps::builder("video/x-raw")
        .field("format", "RGBA")
        .build();
    let v_sink = gst_app::AppSink::builder().caps(&v_caps).sync(false).build();

    pipeline.add_many([
        &src,
        &decodebin,
        &a_queue,
        &a_conv,
        &a_resamp,
        a_sink.upcast_ref(),
        &v_queue,
        &v_conv,
        v_sink.upcast_ref(),
    ])?;
    src.link(&decodebin)?;
    gst::Element::link_many([&a_queue, &a_conv, &a_resamp, a_sink.upcast_ref()])?;
    gst::Element::link_many([&v_queue, &v_conv, v_sink.upcast_ref()])?;

    let aq = a_queue.clone();
    let vq = v_queue.clone();
    decodebin.connect_pad_added(move |_, src_pad| {
        let caps = match src_pad.current_caps() {
            Some(c) => c,
            None => return,
        };
        let name = caps.structure(0).map(|s| s.name().as_str()).unwrap_or("");
        let target = if name.starts_with("audio/") {
            aq.static_pad("sink")
        } else if name.starts_with("video/") {
            vq.static_pad("sink")
        } else {
            None
        };
        if let Some(sink_pad) = target {
            if !sink_pad.is_linked() {
                let _ = src_pad.link(&sink_pad);
            }
        }
    });

    let a_stats = Arc::new(Mutex::new(SinkStats::default()));
    let v_stats = Arc::new(Mutex::new(SinkStats::default()));
    attach_appsink_stats(&a_sink, a_stats.clone());
    attach_appsink_stats(&v_sink, v_stats.clone());

    pipeline.set_state(gst::State::Playing)?;
    let bus = pipeline.bus().ok_or("missing bus")?;
    for msg in bus.iter_timed(gst::ClockTime::from_seconds(10)) {
        match msg.view() {
            gst::MessageView::Eos(..) => break,
            gst::MessageView::Error(err) => {
                return Err(format!("gst error: {} ({:?})", err.error(), err.debug()).into());
            }
            _ => {}
        }
    }
    pipeline.set_state(gst::State::Null)?;

    for (label, st_arc) in [("audio", a_stats), ("video", v_stats)] {
        let st = st_arc.lock().unwrap();
        let avg_us = if st.count > 0 {
            (st.copy_ns_total as f64 / st.count as f64) / 1_000.0
        } else {
            0.0
        };
        let max_us = st.copy_ns_max as f64 / 1_000.0;
        println!(
            "gst.{label}: buffers={}, pts_ms={:?}..{:?}, running_ms={:?}..{:?}, bytes={}, copy_avg_us={avg_us:.2}, copy_max_us={max_us:.2}",
            st.count, st.first_pts_ms, st.last_pts_ms, st.first_running_ms, st.last_running_ms, st.bytes_total
        );
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    probe_cpal()?;
    let clip = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/test_clip.mp4");
    probe_gstreamer(&clip)?;
    Ok(())
}
