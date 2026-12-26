//! Kingy のブラウザの動画再生。MediaSource・SourceBuffer・HTMLVideoElement の裏側（JS にも OS にも依存しない）
//!
//! fMP4（H.264 + AAC）を受けてトラックバッファに持ち、時計に合わせて復号し、
//! 48kHz ステレオの PCM と表示するフレーム、HTMLMediaElement のイベントを返す。
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod audio;
mod avc;
mod color;
mod math;
mod media_source;
mod mime;
mod player;
mod resample;
mod source_buffer;
mod time;
mod track;
mod video;

pub use avc::{AvcInfo, Matrix, parse_avcc};
pub use color::{Converter, Filter, PixelLayout, Yuv};
pub use media_source::{
    DEFAULT_QUOTA, EndOfStreamError, Error, MediaSource, ReadyState as SourceReadyState, SourceEvent,
};
pub use mime::{Limits, can_play_type, is_type_supported, is_type_supported_with};
pub use player::{
    MediaErrorCode, MediaEvent, PlaybackQuality, Player, PlayerConfig, PlayerError, ReadyState, Tick, VideoFrame,
};
pub use resample::{OUT_RATE, Resampler, resample};
pub use source_buffer::{AppendMode, ParseError, SourceBuffer, SourceBufferId};
pub use time::{SEC, TimeRanges, secs_to_us, us_to_secs};
pub use video::{Background, Job};
