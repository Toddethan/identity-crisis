"""Composes the game's music and sound effects from scratch.

Everything here is original and made with math, so there are no samples to
license. Run `python make_sounds.py` in this folder to rebuild the .ogg files.
Needs numpy, scipy and ffmpeg.
"""
import subprocess
import sys

import numpy as np
from scipy.signal import butter, fftconvolve, lfilter, sosfilt

RATE = 44100
TAU = 2 * np.pi
NOTES = {n: i for i, n in enumerate(["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"])}
NOTES.update({"C#": 1, "D#": 3, "F#": 6, "G#": 8})


def midi(name):
    return name if isinstance(name, (int, float)) else NOTES[name[:-1]] + 12 * (int(name[-1]) + 1)


def hz(note):
    return 440.0 * 2 ** ((midi(note) - 69) / 12)


def times(secs):
    return np.arange(int(secs * RATE)) / RATE


def filt(kind, freq, x, order=2):
    return sosfilt(butter(order, freq, kind, fs=RATE, output="sos"), x)


def fade_ends(x, attack=0.002, release=0.02):
    a, r = int(attack * RATE), int(release * RATE)
    x = x.copy()
    x[:a] *= np.linspace(0, 1, a)
    x[-r:] *= np.linspace(1, 0, r)
    return x


# -------------------------------------------------------------- Instruments

rng = np.random.default_rng(7)


def marimba(note, length, vel=1.0):
    f, t = hz(note), times(1.3)
    x = np.sin(TAU * f * t) * np.exp(-t * (3.2 + f / 260))
    x += 0.30 * np.sin(TAU * f * 3.93 * t) * np.exp(-t * (13 + f / 90))
    x += 0.10 * np.sin(TAU * f * 9.2 * t) * np.exp(-t * 48)
    knock = filt("bandpass", (500, 2600), rng.normal(size=t.size)) * np.exp(-t * 190) * 0.22
    return fade_ends(x + knock, 0.0015) * vel


def vibes(note, length, vel=1.0):
    f, t = hz(note), times(length + 1.6)
    x = np.sin(TAU * f * t) * np.exp(-t * 1.5)
    x += 0.16 * np.sin(TAU * f * 4 * t) * np.exp(-t * 5)
    x += 0.04 * np.sin(TAU * f * 10 * t) * np.exp(-t * 22)
    x *= 1 + 0.22 * np.sin(TAU * 5.2 * t)
    x *= np.where(t > length, np.exp(-(t - length) * 5), 1)
    return fade_ends(x, 0.003, 0.1) * vel


def keys(note, length, vel=1.0):
    """A warm electric piano."""
    f, t = hz(note), times(length + 0.35)
    env = np.exp(-t * (0.9 + f / 900))
    body = np.sin(TAU * f * t + (0.55 * vel + 0.15) * np.exp(-t * 2.2) * np.sin(TAU * f * t))
    tine = 0.07 * np.sin(TAU * f * t + 0.8 * np.exp(-t * 9) * np.sin(TAU * f * 14 * t)) * np.exp(-t * 6)
    x = (body + tine) * env
    x *= np.where(t > length, np.exp(-(t - length) * 16), 1)
    return fade_ends(x, 0.004, 0.05) * vel


def bass(note, length, vel=1.0):
    """A plucked upright bass."""
    f, t = hz(note), times(length + 0.12)
    slide = 1 - 0.012 * np.exp(-t * 40)
    p = TAU * f * np.cumsum(slide) / RATE
    x = np.zeros(t.size)
    for k, amp in enumerate([1.0, 0.55, 0.32, 0.17, 0.09, 0.05], 1):
        x += amp * np.sin(k * p + 0.3 * k) * np.exp(-t * (1.6 + 1.5 * k))
    x += filt("bandpass", (350, 1500), rng.normal(size=t.size)) * np.exp(-t * 130) * 0.15
    x *= np.where(t > length, np.exp(-(t - length) * 38), 1)
    return fade_ends(x, 0.004, 0.03) * vel


def pizz(note, length, vel=1.0):
    """A plucked string section."""
    f, t = hz(note), times(0.55)
    x = np.zeros(t.size)
    for cents in (-6, 0, 7):
        g = f * 2 ** (cents / 1200)
        for k in range(1, 9):
            if g * k < 9000:
                x += np.sin(TAU * g * k * t + k) / k ** 1.25 * np.exp(-t * (7 + 3.2 * k))
    return fade_ends(x / 3, 0.002) * vel


def whistle(note, length, vel=1.0):
    """A breathy lead, between a flute and a whistle."""
    f, t = hz(note), times(length + 0.12)
    vib = 1 + 0.006 * np.sin(TAU * 5.4 * t) * np.clip((t - 0.18) / 0.25, 0, 1) - 0.02 * np.exp(-t * 45)
    p = TAU * f * np.cumsum(vib) / RATE
    env = np.minimum(1, t / 0.045) * (0.86 + 0.14 * np.exp(-t * 6))
    env *= np.where(t > length, np.exp(-(t - length) * 32), 1)
    x = np.sin(p) + 0.18 * np.sin(2 * p) + 0.07 * np.sin(3 * p)
    breath = filt("bandpass", (f * 0.8, min(f * 2.4, 15000)), rng.normal(size=t.size)) * 0.09
    return fade_ends((x + breath) * env, 0.004, 0.03) * vel


def pad(note, length, vel=1.0):
    """Slow, soft strings. Returns left and right."""
    f, t = hz(note), times(length + 1.4)
    env = np.minimum(1, t / 0.9) * np.where(t > length, np.exp(-(t - length) * 2.6), 1)
    sides = []
    for spread in ((-9, 3, 8), (-7, -2, 10)):
        x = np.zeros(t.size)
        for cents in spread:
            g = f * 2 ** (cents / 1200)
            for k in range(1, 6):
                x += np.sin(TAU * g * k * t + k * cents) / k ** 2.1
        sides.append(fade_ends(x / 3 * env, 0.01, 0.2) * vel)
    return np.stack(sides)


def snap():
    t = times(0.2)
    x = sum(a * np.exp(-np.maximum(t - d, 0) * 95) * (t >= d) for d, a in ((0, 0.5), (0.011, 1)))
    return filt("bandpass", (1500, 3600), rng.normal(size=t.size)) * x * 1.5


def hat(vel, decay=60):
    t = times(0.16)
    return filt("highpass", 7200, rng.normal(size=t.size)) * np.exp(-t * decay) * vel


def brush(vel):
    t = times(0.26)
    env = np.minimum(1, t / 0.03) * np.exp(-t * 15)
    return filt("bandpass", (900, 6000), rng.normal(size=t.size)) * env * vel


def kick(vel):
    t = times(0.34)
    p = TAU * np.cumsum(48 + 75 * np.exp(-t * 38)) / RATE
    return fade_ends(np.sin(p) * np.exp(-t * 10), 0.002) * vel


def block(note, vel):
    """A soft woodblock, used as a ticking clock."""
    f, t = hz(note), times(0.12)
    return fade_ends((np.sin(TAU * f * t) + 0.4 * np.sin(TAU * f * 2.7 * t)) * np.exp(-t * 60), 0.001) * vel


# -------------------------------------------------------------------- Songs


class Song:
    """A loop. Anything ringing past the end carries on at the start, so it
    repeats without a seam."""

    def __init__(self, bpm, bars, swing=0.5):
        self.beat = 60 / bpm
        self.size = int(round(bars * 4 * self.beat * RATE))
        self.swing = swing
        self.dry = np.zeros((2, self.size))
        self.wet = np.zeros((2, self.size))

    def secs(self, beats):
        whole = np.floor(beats)
        part = beats - whole
        # Pushes off-beats later for a shuffle.
        bent = part * 2 * self.swing if part < 0.5 else self.swing + (part - 0.5) * 2 * (1 - self.swing)
        return (whole + bent) * self.beat

    def put(self, beats, sound, gain=1.0, pan=0.0, echo=0.2, loose=0.004):
        at = int((self.secs(beats) + rng.normal() * loose) * RATE)
        if sound.ndim == 1:
            angle = (pan + 1) * np.pi / 4
            sound = np.stack([sound * np.cos(angle), sound * np.sin(angle)]) * 1.25
        where = (at + np.arange(sound.shape[1])) % self.size
        self.dry[:, where] += sound * gain
        self.wet[:, where] += sound * gain * echo

    def mix(self, loud, room=1.5):
        t = times(room * 1.6)
        shape = np.exp(-t * 6.9 / room) * np.minimum(1, t / 0.012)
        out = self.dry.copy()
        for side in range(2):
            impulse = filt("bandpass", (220, 5200), rng.normal(size=t.size)) * shape
            impulse /= np.sqrt((impulse**2).sum())
            pulse = np.zeros(self.size)
            pulse[: t.size] = impulse
            # Multiplying spectra wraps round, just like the loop does.
            out[side] += np.fft.irfft(np.fft.rfft(self.wet[side]) * np.fft.rfft(pulse), self.size)
        spectrum = np.fft.rfft(out)
        freq = np.fft.rfftfreq(self.size, 1 / RATE)
        spectrum[:, freq < 32] = 0
        # A little extra air on top.
        spectrum *= 1 + 0.6 * freq**2 / (freq**2 + 3000.0**2)
        out = np.fft.irfft(spectrum, self.size)
        out *= loud / np.sqrt((out**2).mean())
        return np.tanh(out * 1.1) / 1.1


CHORDS = {
    # name: bass root, fifth, voicing
    "Dm9": ("D2", "A2", ["F3", "A3", "C4", "E4"]),
    "Dm6": ("D2", "A2", ["F3", "A3", "B3", "E4"]),
    "Gm9": ("G2", "D2", ["F3", "Bb3", "D4", "A4"]),
    "A7": ("A2", "E2", ["G3", "Bb3", "C#4", "E4"]),
    "Bb": ("Bb2", "F2", ["F3", "A3", "D4", "F4"]),
    "Em": ("E2", "Bb2", ["G3", "Bb3", "D4", "E4"]),
    "C9": ("C2", "G2", ["E3", "Bb3", "D4", "G4"]),
    "F": ("F2", "C2", ["E3", "A3", "C4", "G4"]),
    "Asus": ("A2", "E2", ["G3", "B3", "D4", "E4"]),
}

A_CHORDS = [["Dm9"], ["Dm6"], ["Gm9"], ["A7"], ["Dm9"], ["Bb"], ["Em", "A7"], ["Dm6"]]
B_CHORDS = [["Gm9"], ["C9"], ["F"], ["Bb"], ["Em"], ["A7"], ["Dm9"], ["A7"]]

# (bar, beat, length, note). The tune asks a question, then answers it.
A_TUNE = [
    (0, 0, 0.5, "D5"), (0, 0.5, 0.5, "F5"), (0, 1, 1, "A5"), (0, 2.5, 0.5, "G#5"), (0, 3, 1, "A5"),
    (1, 1.5, 0.5, "F5"), (1, 2, 1.5, "D5"),
    (2, 0, 0.5, "D5"), (2, 0.5, 0.5, "G5"), (2, 1, 1, "Bb5"), (2, 2.5, 0.5, "A5"), (2, 3, 1, "Bb5"),
    (3, 1.5, 0.5, "G5"), (3, 2, 1, "E5"), (3, 3, 1, "C#5"),
    (4, 0, 0.5, "D5"), (4, 0.5, 0.5, "F5"), (4, 1, 1, "A5"), (4, 2.5, 0.5, "G#5"), (4, 3, 1, "A5"),
    (5, 0, 1, "D6"), (5, 1.5, 0.5, "Bb5"), (5, 2, 0.5, "A5"), (5, 2.5, 0.5, "G5"), (5, 3, 1, "F5"),
    (6, 0, 0.5, "G5"), (6, 0.5, 0.5, "Bb5"), (6, 1, 0.5, "G5"), (6, 1.5, 0.5, "E5"),
    (6, 2, 0.5, "C#5"), (6, 2.5, 0.5, "E5"), (6, 3, 0.5, "Bb4"), (6, 3.5, 0.5, "A4"),
    (7, 0, 1.5, "D5"), (7, 2.5, 0.5, "A4"), (7, 3, 0.5, "D5"),
]  # fmt: skip
B_TUNE = [
    (0, 0, 1.4, "Bb5"), (0, 1.5, 0.45, "A5"), (0, 2, 0.95, "G5"), (0, 3, 0.95, "F5"),
    (1, 0, 1.8, "E5"), (1, 2, 0.95, "G5"), (1, 3, 0.95, "Bb5"),
    (2, 0, 1.4, "A5"), (2, 1.5, 0.45, "G5"), (2, 2, 0.95, "F5"), (2, 3, 0.95, "E5"),
    (3, 0, 2.2, "D5"), (3, 2.5, 0.45, "F5"), (3, 3, 0.95, "A5"),
    (4, 0, 1.4, "G5"), (4, 1.5, 0.45, "F5"), (4, 2, 0.95, "E5"), (4, 3, 0.95, "D5"),
    (5, 0, 0.95, "C#5"), (5, 1, 0.95, "E5"), (5, 2, 0.95, "G5"), (5, 3, 0.95, "Bb5"),
    (6, 0, 3.2, "A5"),
    (7, 1.5, 0.45, "E5"), (7, 2, 0.45, "G5"), (7, 2.5, 0.45, "E5"), (7, 3, 0.8, "C#5"),
]  # fmt: skip


def chord_at(chords, bar, beat):
    parts = chords[bar % len(chords)]
    return parts[int(beat // (4 / len(parts)))]


def walk(song, start, chords, gain, following):
    """A walking bass line that steps into each new chord."""
    for bar in range(8):
        parts = chords[bar]
        after = chords[bar + 1][0] if bar < 7 else following
        for i, name in enumerate(parts):
            root, fifth, _ = CHORDS[name]
            target = midi(CHORDS[parts[i + 1] if i + 1 < len(parts) else after][0])
            at = start + bar * 4 + i * 4 / len(parts)
            lead = target - 1 if midi(root) < target else target + 1
            if len(parts) == 2:
                line = [(0, midi(root)), (1, lead)]
            else:
                line = [(0, midi(root)), (1, midi(fifth)), (2, midi(root) + (12 if midi(root) < 41 else 0)), (3, lead)]
            for beat, note in line:
                song.put(at + beat, bass(note, song.beat * 0.86, 1.0 if beat == 0 else 0.85), gain, 0, 0.05)
            if bar % 4 == 3 and len(parts) == 1:
                song.put(at + 2.5, bass(midi(root), song.beat * 0.25, 0.5), gain, 0, 0.05)


def groove(song, start, bars, full):
    for bar in range(bars):
        at = start + bar * 4
        for beat in (1, 3):
            song.put(at + beat, snap(), 0.40, 0.15, 0.5)
        if full:
            for beat, vel in ((0, 0.5), (1, 0.8), (1.5, 0.45), (2, 0.5), (3, 0.8), (3.5, 0.45)):
                song.put(at + beat, hat(vel), 0.20, -0.3, 0.12)
            song.put(at, kick(1.0), 0.40, 0, 0.02)
            song.put(at + 2.5, kick(0.6), 0.40, 0, 0.02)
            for beat in (1, 3):
                song.put(at + beat, brush(0.8), 0.30, -0.1, 0.3)
        else:
            song.put(at, kick(0.8), 0.42, 0, 0.02)
            song.put(at + 3.5, hat(0.4), 0.20, -0.3, 0.12)


def comp(song, start, chords, gain, hits=((0, 0.9), (1.5, 0.35))):
    for bar in range(8):
        for beat, length in hits:
            for i, note in enumerate(CHORDS[chord_at(chords, bar, beat)][2]):
                song.put(start + bar * 4 + beat, keys(note, length * song.beat, 0.8), gain, -0.25 + 0.12 * i, 0.25)
        if len(chords[bar]) == 2:
            for i, note in enumerate(CHORDS[chords[bar][1]][2]):
                song.put(start + bar * 4 + 2, keys(note, song.beat * 0.9, 0.8), gain, -0.25 + 0.12 * i, 0.25)


def tune(song, start, notes, instrument, gain, pan=0.0, shift=0, echo=0.35):
    for bar, beat, length, note in notes:
        vel = 1.0 if beat in (0, 1, 3) else 0.85
        song.put(start + bar * 4 + beat, instrument(midi(note) + shift, length * song.beat, vel), gain, pan, echo)


def menu_music():
    song = Song(116, 40, swing=0.62)
    # A sneaky start: bass and finger snaps, with a hint of the tune.
    walk(song, 0, A_CHORDS, 0.27, "Dm9")
    groove(song, 0, 8, False)
    for bar in (1, 3, 5):
        name = A_CHORDS[bar][0]
        for i, note in enumerate(CHORDS[name][2][1:]):
            song.put(bar * 4 + 2.5 + i * 0.5, vibes(midi(note) + 12, 0.6), 0.20, 0.3, 0.6)
    for i, note in enumerate(["A4", "C#5", "E5", "G5"]):
        song.put(7 * 4 + 2 + i * 0.5, marimba(note, 0.4), 0.26, 0.1, 0.4)
    for part, (chords, notes) in enumerate([(A_CHORDS, A_TUNE), (A_CHORDS, A_TUNE), (B_CHORDS, B_TUNE), (A_CHORDS, A_TUNE)]):
        start = 32 + part * 32
        walk(song, start, chords, 0.26, "Gm9" if part == 1 else "Dm9")
        groove(song, start, 8, True)
        comp(song, start, chords, 0.105)
        if part == 2:
            tune(song, start, notes, whistle, 0.15, 0.05, 0, 0.45)
            for bar in range(8):
                voicing = CHORDS[chords[bar][0]][2]
                for i in range(8):
                    note = voicing[[0, 1, 2, 3, 2, 1, 2, 1][i]]
                    song.put(start + bar * 4 + i * 0.5, pizz(note, 0.3, 0.9 if i % 2 == 0 else 0.6), 0.15, 0.4, 0.3)
        else:
            tune(song, start, notes, marimba, 0.30, 0.08)
        if part in (1, 3):
            # Plucked strings answer in the gaps.
            for bar, beat, note in ((1, 3, "A4"), (1, 3.5, "B4"), (3, 0, "G4"), (3, 0.5, "Bb4"), (5, 0, "D4"), (5, 1, "F4"), (7, 1.5, "F4"), (7, 2, "E4")):
                song.put(start + bar * 4 + beat, pizz(note, 0.3), 0.25, -0.45, 0.4)
        if part == 3:
            tune(song, start, notes, vibes, 0.075, 0.35, 12, 0.6)
    return song.mix(0.15)


def game_music():
    """Calm and sparse, so people can talk over it."""
    song = Song(84, 40, swing=0.54)
    calm = [["Dm9"], ["Bb"], ["Gm9"], ["Asus"], ["Dm9"], ["F"], ["Gm9"], ["A7"]]
    lift = [["Bb"], ["C9"], ["F"], ["Dm9"], ["Gm9"], ["C9"], ["Bb"], ["Asus"]]
    for part, chords in enumerate([calm, calm, lift, calm, calm]):
        start = part * 32
        for bar in range(8):
            at = start + bar * 4
            root, fifth, voicing = CHORDS[chords[bar][0]]
            for i, note in enumerate(voicing):
                song.put(at, pad(note, song.beat * 3.7, 0.8), 0.055, 0, 0.5)
            song.put(at, bass(root, song.beat * 1.9), 0.19, 0, 0.05)
            song.put(at + 2.5, bass(root, song.beat * 0.4, 0.6), 0.19, 0, 0.05)
            song.put(at + 3, bass(fifth, song.beat * 0.8, 0.7), 0.19, 0, 0.05)
            # The clock.
            if part != 0 or bar >= 4:
                for i in range(4):
                    song.put(at + i, block("A5" if i % 2 == 0 else "E5", 0.7 if i == 0 else 0.5), 0.13, 0.5 if i % 2 else -0.5, 0.5, 0)
            if part in (1, 2, 4):
                for beat, vel in ((0.5, 0.4), (1, 0.7), (1.5, 0.4), (2.5, 0.4), (3, 0.7), (3.5, 0.4)):
                    song.put(at + beat, hat(vel, 85), 0.08, 0.25, 0.1)
                song.put(at, kick(0.7), 0.22, 0, 0.02)
                song.put(at + 2, kick(0.45), 0.22, 0, 0.02)
            # Soft broken chords, busier later on.
            pattern = [(0, 0), (1.5, 2), (2, 3), (3, 1)] if part % 2 == 0 else [(0, 0), (0.5, 1), (1.5, 3), (2, 2), (3, 1), (3.5, 2)]
            for beat, i in pattern:
                song.put(at + beat, keys(voicing[i], song.beat * 1.1, 0.8), 0.15, -0.3 + 0.2 * i, 0.4)
        # Now and then, a memory of the menu tune.
        hints = [(1, 1, "A5"), (1, 2, "G5"), (1, 2.5, "F5"), (3, 1, "E5"), (3, 2, "D5"), (5, 1, "C5"), (5, 1.5, "E5"), (5, 2, "A5"), (7, 1, "G5"), (7, 2, "E5"), (7, 3, "C#5")]
        if part == 2:
            hints = [(0, 1, "D5"), (0, 2, "F5"), (1, 0, "E5"), (2, 1, "G5"), (2, 2, "A5"), (3, 0, "F5"), (4, 1, "Bb5"), (4, 2, "A5"), (5, 0, "G5"), (6, 1, "F5"), (6, 2, "D5"), (7, 0, "E5")]
        if part != 0:
            for bar, beat, note in hints:
                song.put(start + bar * 4 + beat, vibes(note, song.beat * 1.4, 0.8), 0.13, 0.2 if bar % 2 else -0.2, 0.9)
    return song.mix(0.11, room=2.4)


# ------------------------------------------------------------------ Effects


def stereo(length):
    return np.zeros((2, int(length * RATE)))


def lay(out, at, sound, gain=1.0, pan=0.0):
    i = int(at * RATE)
    n = min(sound.shape[-1], out.shape[1] - i)
    angle = (pan + 1) * np.pi / 4
    out[0, i : i + n] += sound[:n] * gain * np.cos(angle) * 1.414
    out[1, i : i + n] += sound[:n] * gain * np.sin(angle) * 1.414


def airy(x, amount, room=0.8):
    t = times(room)
    n = x.shape[1]
    wet = np.stack([fftconvolve(side, filt("bandpass", (400, 7000), rng.normal(size=t.size)) * np.exp(-t * 6.9 / room))[:n] for side in x])
    return x + wet * amount * np.abs(x).max() / max(np.abs(wet).max(), 1e-9)


def finish(x, peak):
    n = int(0.03 * RATE)
    x[:, -n:] *= np.linspace(1, 0, n)
    return x * peak / np.abs(x).max()


def whoosh(length, low, high, peak_at):
    """Air moving, sweeping up or down in pitch."""
    t = times(length)
    freq = np.geomspace(low, high, t.size)
    noise, out, a, b = rng.normal(size=t.size), np.zeros(t.size), 0.0, 0.0
    for i in range(t.size):
        g = 2 * np.sin(np.pi * freq[i] / RATE)
        high_part = noise[i] - a - 0.7 * b
        b += g * high_part
        a += g * b
        out[i] = b
    part = t / length
    env = np.where(part < peak_at, (part / peak_at) ** 2, ((1 - part) / (1 - peak_at)) ** 2.2)
    return out * env


def tap(freq, decay, length=0.12):
    t = times(length)
    return fade_ends(np.sin(TAU * freq * (t + 0.004 * (1 - np.exp(-t * 90)))) * np.exp(-t * decay), 0.001)


def paper(vel, low=1800, decay=120):
    t = times(0.09)
    return filt("bandpass", (low, 9000), rng.normal(size=t.size)) * np.exp(-t * decay) * vel


def effects():
    made = {}

    x = stereo(0.12)
    lay(x, 0, tap(620, 70), 1)
    lay(x, 0, paper(0.25, 2500, 260))
    made["click"] = finish(x, 0.30)

    x = stereo(0.30)
    lay(x, 0, whoosh(0.17, 900, 5200, 0.7), 1.0)
    lay(x, 0.125, paper(0.9, 1500, 100))
    lay(x, 0.125, tap(190, 60), 0.5)
    made["deal"] = finish(x, 0.34)

    x = stereo(0.32)
    lay(x, 0, paper(0.6, 2600, 170), 1, -0.2)
    lay(x, 0.02, whoosh(0.12, 1400, 4200, 0.5), 0.7)
    lay(x, 0.13, paper(1.0, 1700, 110), 1, 0.2)
    lay(x, 0.13, tap(250, 55), 0.55)
    made["flip"] = finish(x, 0.36)

    # Your turn: two bells, the same notes as before.
    x = stereo(1.5)
    for at, note in ((0, "E5"), (0.16, "A5")):
        lay(x, at, vibes(note, 0.5), 1.0, -0.15 if at == 0 else 0.15)
        lay(x, at, marimba(note, 0.5), 0.5)
    made["turn"] = finish(airy(x, 0.10), 0.42)

    x = stereo(0.35)
    lay(x, 0, whoosh(0.3, 700, 2600, 0.45))
    made["pass"] = finish(x, 0.13)

    x = stereo(0.7)
    lay(x, 0, marimba("F4", 0.3), 1.0)
    lay(x, 0.13, marimba("Db4", 0.4), 1.0)
    made["wrong"] = finish(airy(x, 0.06), 0.32)

    x = stereo(1.3)
    for i, note in enumerate(["D5", "A5", "D6"]):
        lay(x, i * 0.085, marimba(note, 0.4), 1.0, -0.3 + 0.3 * i)
        lay(x, i * 0.085, vibes(note, 0.3), 0.4)
    made["solved"] = finish(airy(x, 0.12), 0.36)

    # You got it: a run up to a bright chord and a shimmer.
    x = stereo(2.8)
    for i, note in enumerate(["D4", "A4", "D5", "F#5", "A5"]):
        lay(x, i * 0.075, marimba(note, 0.4), 0.9, -0.4 + 0.2 * i)
    for i, note in enumerate(["D4", "F#4", "A4", "E5", "A5", "D6"]):
        lay(x, 0.40 + i * 0.008, keys(note, 1.2), 0.45, -0.4 + 0.16 * i)
        lay(x, 0.40, vibes(note, 1.0), 0.35)
    lay(x, 0.40, kick(1.0), 0.9)
    for i in range(14):
        note = midi(["D6", "E6", "F#6", "A6", "B6", "D7"][i % 6])
        lay(x, 0.46 + i * 0.055, vibes(note, 0.15), 0.16 * (1 - i / 18), np.sin(i * 2.4) * 0.7)
    made["win"] = finish(airy(x, 0.14, 1.4), 0.68)

    x = stereo(0.45)
    lay(x, 0, marimba("D5", 0.2), 1.0)
    lay(x, 0.07, marimba("A5", 0.2), 1.0)
    made["join"] = finish(airy(x, 0.06), 0.28)
    x = stereo(0.45)
    lay(x, 0, marimba("A4", 0.2), 1.0)
    lay(x, 0.08, marimba("D4", 0.2), 1.0)
    made["leave"] = finish(airy(x, 0.06), 0.28)

    x = stereo(0.14)
    lay(x, 0, block("A5", 1.0))
    made["tick"] = finish(x, 0.30)

    # The podium: a drum for each step rising, then the winner's chord at 1.6 s.
    x = stereo(5.2)
    for at, note, drum in ((0.2, "D4", 0.7), (0.6, "F4", 0.8), (1.0, "A4", 1.0)):
        lay(x, at, kick(1.0), drum)
        lay(x, at, brush(1.0), 0.25)
        for shift in (0, 12):
            lay(x, at, marimba(midi(note) + shift, 0.4), 0.55)
            lay(x, at, pizz(midi(note) + shift, 0.4), 0.45, 0.3)
    roll = np.arange(1.15, 1.58, 0.045)
    for i, at in enumerate(roll):
        lay(x, at, brush(1.0), 0.08 + 0.25 * i / roll.size, np.sin(i) * 0.4)
    lay(x, 1.6, kick(1.0), 1.3)
    t = times(1.8)
    lay(x, 1.6, filt("highpass", 4200, rng.normal(size=t.size)) * np.exp(-t * 3.2), 0.16, 0.2)
    for i, note in enumerate(["D3", "A3", "D4", "F#4", "A4", "D5", "F#5"]):
        lay(x, 1.6, keys(note, 2.4), 0.42, -0.5 + 0.16 * i)
        lay(x, 1.6, pizz(note, 0.4), 0.30, 0.5 - 0.16 * i)
    lay(x, 1.6, bass("D2", 2.2), 0.7)
    for at, length, note in ((1.6, 0.28, "A5"), (1.93, 0.13, "A5"), (2.08, 0.28, "B5"), (2.40, 0.28, "A5"), (2.72, 1.5, "D6")):
        lay(x, at, whistle(note, length), 0.40)
        lay(x, at, vibes(note, length), 0.40, 0.25)
    made["fanfare"] = finish(airy(x, 0.12, 1.6), 0.90)
    return made


# --------------------------------------------------------------------- Save


def save(name, sound, quality):
    data = (np.clip(sound, -1, 1).T * 32767).astype("<i2").tobytes()
    command = ["ffmpeg", "-y", "-loglevel", "error", "-f", "s16le", "-ar", str(RATE), "-ac", "2", "-i", "-"]
    subprocess.run([*command, "-map_metadata", "-1", "-c:a", "libvorbis", "-q:a", str(quality), f"{name}.ogg"], input=data, check=True)
    peak, level = np.abs(sound).max(), 20 * np.log10(np.sqrt((sound**2).mean()))
    print(f"{name:8} {sound.shape[1] / RATE:6.2f} s  {sound.shape[1]:8} samples  peak {peak:.2f}  level {level:.1f} dB")


if __name__ == "__main__":
    wanted = sys.argv[1:]
    if not wanted or "menu" in wanted:
        save("menu", menu_music(), 5)
    if not wanted or "game" in wanted:
        save("game", game_music(), 4)
    if not wanted or "effects" in wanted:
        for name, sound in effects().items():
            save(name, sound, 4)
