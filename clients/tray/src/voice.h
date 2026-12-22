#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QString>

#include <cstdint>

#include "rust/cxx.h"

namespace fallingfast {

// The microphone, open only between voiceMicOpen and voiceMicClose. Returns
// an error in plain words, or "" when it records. The device is asked for
// PCM16 24 kHz mono; when it cannot do that its preferred format is used
// and Rust converts (see voiceMicRate, voiceMicChannels, voiceMicKind).
QString voiceMicOpen();

// Stops and releases the microphone; what it heard, raw, in the format of
// the last open. Empty when it was not open.
QByteArray voiceMicClose();

// The format of the last open: rate in Hz, channels, and the sample kind
// (0: unsigned 8 bit, 1: signed 16 bit, 2: signed 32 bit, 3: float).
std::int32_t voiceMicRate();
std::int32_t voiceMicChannels();
std::int32_t voiceMicKind();

// A second microphone, for the wake phrase: open from voiceWakeOpen until
// voiceWakeClose. What it hears goes to the callback (GUI thread) as it
// comes, raw, in the format given back; nothing is kept here. An empty piece
// means the microphone is gone (unplugged): it is closed by then.
QString voiceWakeOpen(std::int32_t& rate, std::int32_t& channels, std::int32_t& kind);
void voiceWakeClose();
void voiceOnWakeSound(rust::Fn<void(rust::Slice<const std::uint8_t>)> callback);

// Runs the callback (GUI thread) when a recording reaches its longest: the
// microphone has stopped by then; voiceMicClose still returns what it heard.
void voiceOnMicFull(rust::Fn<void()> callback);

// Speaks the text, replacing what is being spoken. The speech engine is
// created on the first call. False when there is no engine to speak with.
bool voiceSay(const QString& text);

// Stops speaking.
void voiceStopSpeaking();

// -1 while speaking; else milliseconds since speech last ended (a large
// number when nothing was ever spoken).
std::int64_t voiceIdleMs();

}
