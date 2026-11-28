// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.util.Log;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

final class GuestAudio {
    private static final String TAG = "UnkernelAudio";
    private AudioTrack track;

    static void play(long session) {
        GuestAudio output = new GuestAudio();
        try {
            for (byte[] packet; (packet = NativeVm.readAudio(session)) != null;) {
                try {
                    output.accept(packet);
                } catch (IllegalArgumentException | IllegalStateException invalid) {
                    Log.w(TAG, "Guest playback failed", invalid);
                    output.release();
                }
            }
        } finally {
            output.release();
        }
    }

    private void accept(byte[] packet) {
        switch (packet[0]) {
            case 1 -> configure(packet);
            case 2 -> { if (track != null) track.play(); }
            case 3 -> write(packet);
            case 4 -> { if (track != null) { track.pause(); track.flush(); } }
            case 5 -> { if (track != null) track.stop(); }
            case 6 -> release();
            default -> {}
        }
    }

    private void configure(byte[] packet) {
        release();
        ByteBuffer data = ByteBuffer.wrap(packet, 1, packet.length - 1).order(ByteOrder.LITTLE_ENDIAN);
        int rate = data.getInt();
        int channels = data.getInt() == 1 ? AudioFormat.CHANNEL_OUT_MONO : AudioFormat.CHANNEL_OUT_STEREO;
        int encoding = data.getInt() == 1 ? AudioFormat.ENCODING_PCM_8BIT : AudioFormat.ENCODING_PCM_16BIT;
        int buffer = AudioTrack.getMinBufferSize(rate, channels, encoding);
        if (buffer <= 0) return;
        track = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                .setAudioFormat(new AudioFormat.Builder().setSampleRate(rate)
                        .setChannelMask(channels).setEncoding(encoding).build())
                .setBufferSizeInBytes(buffer)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .build();
    }

    private void write(byte[] packet) {
        if (track == null || track.getPlayState() != AudioTrack.PLAYSTATE_PLAYING) return;
        int offset = 1;
        while (offset < packet.length) {
            int n = track.write(packet, offset, packet.length - offset, AudioTrack.WRITE_BLOCKING);
            if (n <= 0) return;
            offset += n;
        }
    }

    private void release() {
        if (track != null) {
            track.release();
            track = null;
        }
    }
}
