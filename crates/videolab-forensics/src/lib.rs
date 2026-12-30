pub mod media_pipe;
pub mod models;
pub mod motion_camera;
pub mod shots_transitions;
pub mod spatial_visual;

pub use media_pipe::{
    decode_audio_mono_22k_sync, measure_clip_rms_dbfs_sync, probe_media_sync,
    stream_video_frames_320_sync, validate_local_media_path, DecodedFrame320, MediaProbe,
    AUDIO_SAMPLE_RATE, MAX_ANALYSIS_SEC, MAX_STREAM_FPS, MAX_STREAM_WIDTH,
};
pub use models::*;
pub use spatial_visual::pick_best_product_frames;
