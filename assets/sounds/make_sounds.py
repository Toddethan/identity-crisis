"""Makes the sound effects from scratch.

The music, menu.ogg and game.ogg, isn't made here.

Everything here is original and made with math, so there are no samples to
license. Run `python make_sounds.py` in this folder to rebuild the .ogg files.
Needs numpy, scipy and ffmpeg.
"""
import subprocess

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


def blip(note, length):
    """One character of code: a tiny hollow computer beep."""
    f, t = hz(note), times(length)
    x = sum(np.sin(TAU * f * k * t) / k for k in (1, 3, 5) if f * k < 15000)
    return fade_ends(x * np.exp(-t * 55), 0.001, 0.006)


def zap(high, low, length):
    """A laser-like fall in pitch, with a metallic ring to it."""
    t = times(length)
    freq = low + (high - low) * np.exp(-t * 42)
    p = TAU * np.cumsum(freq) / RATE
    return fade_ends(np.sin(p + 1.6 * np.exp(-t * 25) * np.sin(p * 1.41)) * np.exp(-t * 26), 0.001)


def thump(length):
    t = times(length)
    p = TAU * np.cumsum(70 + 130 * np.exp(-t * 60)) / RATE
    return fade_ends(np.sin(p) * np.exp(-t * 28), 0.002)


def paper(vel, low=1800, decay=120):
    t = times(0.09)
    return filt("bandpass", (low, 9000), rng.normal(size=t.size)) * np.exp(-t * decay) * vel


def resonate(x, tracks):
    """Runs a sound through resonances whose pitch and width can move."""
    out = np.zeros(x.size)
    for freq, width, gain in tracks:
        freq, width = np.broadcast_to(freq, x.shape), np.broadcast_to(width, x.shape)
        r = np.exp(-np.pi * width / RATE)
        a1, a2, b = 2 * r * np.cos(TAU * freq / RATE), -r * r, (1 - r * r) * 0.5
        y1 = y2 = 0.0
        x2 = np.concatenate([[0, 0], x[:-2]])
        part = np.empty(x.size)
        for n, (p1, p2, pb, now) in enumerate(zip(a1.tolist(), a2.tolist(), b.tolist(), (x - x2).tolist())):
            y = pb * now + p1 * y1 + p2 * y2
            part[n] = y
            y2, y1 = y1, y
        out += part * gain
    return out


def quack(pitch=212, length=0.27):
    """A duck. Its voice is a rough buzz, shaped by a bill that opens and shuts."""
    t = times(length)
    part = t / length
    drift = filt("lowpass", 90, rng.normal(size=t.size)) * 0.10
    f = pitch * np.interp(part, [0, 0.10, 0.34, 0.75, 1], [0.84, 1.07, 1.12, 0.97, 0.76]) * (1 + drift)
    phase = np.cumsum(f) / RATE
    # Each puff of air is a sharp pulse. Every other one is weaker, and no two
    # are quite alike, which is where the rasp comes from.
    puff = np.floor(phase).astype(int)
    strength = (1 - 0.34 * (np.arange(puff[-1] + 2) % 2)) * rng.normal(1, 0.10, puff[-1] + 2)
    into = phase % 1
    pulse = np.where(into < 0.26, np.sin(np.pi * into / 0.26) ** 2, 0) * strength[puff]
    source = np.diff(pulse, n=2, prepend=[0, 0]) * 260
    breath = filt("highpass", 900, rng.normal(size=t.size)) * (0.03 + 0.15 * pulse)
    bill = np.interp(part, [0, 0.16, 0.5, 0.86, 1], [0.1, 0.85, 1.0, 0.55, 0.0])
    voice = resonate(source + breath * 0.55, [
        (700 + 480 * bill, 130, 1.0),
        (1480 + 460 * bill, 150, 4.6),
        (2500 + 330 * bill, 220, 7.0),
        (3420, 380, 4.5),
        (4700, 600, 2.6),
    ])
    env = np.interp(part, [0, 0.035, 0.18, 0.7, 0.9, 1], [0, 0.8, 1, 0.86, 0.45, 0])
    voice = np.tanh(voice * env / np.abs(voice).max() * 2.1)
    return fade_ends(filt("highpass", 260, voice), 0.002, 0.012)


def wood(size, length=0.3, ring=1.0):
    """How a piece of wood answers a knock. 1 is a log, and smaller is higher."""
    t = times(length)
    x = np.zeros(t.size)
    for k, (ratio, amp) in enumerate(((1, 1.0), (1.83, 0.8), (2.71, 0.72), (4.15, 0.5), (5.9, 0.4), (8.3, 0.28), (11.7, 0.16))):
        f = 205 / size * ratio * rng.uniform(0.96, 1.04)
        if f < 15000:
            x += amp * np.sin(TAU * f * t + rng.uniform(0, 0.6)) * np.exp(-t * (20 + 15 * k + 13 / size) / ring)
    return x


def snap(size, vel=1.0):
    """A piece of wood breaking: a few splinters let go, then it rings."""
    hits = np.zeros(int(0.035 * RATE))
    for _ in range(rng.integers(3, 8)):
        hits[int(rng.exponential(0.006) * RATE) % hits.size] += rng.uniform(0.3, 1) * rng.choice([-1, 1])
    body = fftconvolve(hits, wood(size, 0.2, 0.7))
    t = times(0.05)
    crack = filt("bandpass", (1800, 9000), rng.normal(size=t.size)) * np.exp(-t * 130) * 0.9
    body[: crack.size] += crack
    return fade_ends(body, 0.0006) * vel


def gnaw(length, vel=1.0, log=1.0):
    """One pull of a beaver's teeth: they catch and slip on the grain, hundreds
    of times a second, and the log rings under them."""
    n = int(length * RATE)
    slips = np.zeros(n)
    at = 0.0
    while at < length:
        part = at / length
        press = np.sin(np.pi * part ** 0.75) ** 0.8
        slips[int(at * RATE)] += press * rng.gamma(2.2, 0.45) * rng.choice([1, 1, -1])
        at += rng.gamma(5, 1 / 5) / np.interp(part, [0, 0.4, 1], [230, 520, 360])
    body = fftconvolve(slips, wood(log, 0.16, 0.45))[: n + int(0.07 * RATE)]
    shaving = np.zeros(body.size)
    grit = fftconvolve(slips, filt("bandpass", (2200, 8800), rng.normal(size=260)) * np.exp(-np.arange(260) / 46))[:n]
    shaving[:n] = grit
    # The teeth landing.
    tooth = wood(0.34, 0.05, 0.5) * 0.7
    body[: tooth.size] += tooth
    return fade_ends(body * 0.55 + shaving * 0.62, 0.001, 0.03) * vel


def tail_slap():
    """A beaver's big flat tail coming down."""
    t = times(0.5)
    deep = np.sin(TAU * np.cumsum(58 + 95 * np.exp(-t * 34)) / RATE) * np.exp(-t * 11)
    slap = filt("bandpass", (380, 3600), rng.normal(size=t.size)) * (np.exp(-t * 58) + 0.5 * np.exp(-np.maximum(0, t - 0.011) * 75) * (t > 0.011))
    x = deep * 1.1 + slap * 0.9
    x[: int(0.3 * RATE)] += wood(0.9, 0.3, 0.8) * 0.22
    return fade_ends(x, 0.0008, 0.05)


def grunt(pitch, length):
    """A small, contented beaver noise through a closed mouth."""
    t = times(length)
    part = t / length
    phase = np.cumsum(pitch * np.interp(part, [0, 0.4, 1], [0.9, 1.14, 0.82]) * (1 + filt("lowpass", 60, rng.normal(size=t.size)) * 0.12)) / RATE
    source = np.maximum(0, np.sin(TAU * phase)) ** 3 - 0.25 + filt("bandpass", (300, 2500), rng.normal(size=t.size)) * 0.12
    return fade_ends(resonate(source, [(330, 90, 1.0), (980, 160, 0.35), (2200, 300, 0.10)]) * np.sin(np.pi * part) ** 0.7, 0.01, 0.03)


def small_room(x, amount):
    """A few early echoes and a short, warm tail, different in each ear."""
    wet = np.zeros_like(x)
    t = times(0.55)
    for side in range(2):
        echo = filt("lowpass", 5200, rng.normal(size=t.size)) * np.exp(-t * 11) * np.minimum(1, t / 0.012) * 0.045
        for _ in range(9):
            echo[int(rng.uniform(0.006, 0.05) * RATE)] += rng.uniform(0.12, 0.34) * rng.choice([-1, 1])
        wet[side] = fftconvolve(x[side], echo)[: x.shape[1]]
    return x + filt("highpass", 180, wet) * amount


def polish(x, peak):
    """Evens out the loudest moments the way a mastering engineer would."""
    level = np.sqrt(filt("lowpass", 18, np.maximum(0, (x**2).mean(0)), 1).clip(1e-9))
    loud = np.maximum(1, level / (np.percentile(level, 88) + 1e-9)) ** -0.45
    x = np.tanh(x * loud / np.abs(x * loud).max() * 1.5)
    return x / np.abs(x).max() * peak


def effects():
    made = {}

    # Buttons: a burst of falling code, ending in a deep digital thump.
    x = stereo(0.34)
    for i, note in enumerate(["A6", "E7", "D6", "A5", "E6"]):
        lay(x, i * 0.017, blip(note, 0.03), 0.62 - 0.07 * i, 0.5 - 0.25 * i)
    lay(x, 0, zap(2600, 160, 0.13), 0.45)
    lay(x, 0.012, thump(0.16), 0.9)
    # The same code again, quieter, like an echo down a corridor.
    for i, note in enumerate(["E7", "A6", "E6"]):
        lay(x, 0.115 + i * 0.022, blip(note, 0.03), 0.13, -0.6 + 0.6 * i)
    made["click"] = finish(airy(x, 0.07, 0.3), 0.34)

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

    # An emote: a soft bubble popping up.
    x = stereo(0.24)
    t = times(0.12)
    rise = TAU * np.cumsum(330 + 520 * (t / 0.12) ** 1.6) / RATE
    lay(x, 0, fade_ends(np.sin(rise) * np.exp(-t * 16), 0.004), 1.0)
    lay(x, 0.075, marimba("A5", 0.1), 0.35)
    made["emote"] = finish(airy(x, 0.05, 0.3), 0.26)

    # The studio logo. Its tail slaps down, a beaver gnaws at it, it bursts
    # into chips, and the duck half gets the last word. The times match
    # src/splash.rs, which takes a bite out of the logo with every gnaw.
    x = stereo(4.3)
    lay(x, 0.13, tail_slap(), 0.95)
    for start, gap, hard in ((0.62, 0.100, 0.70), (1.36, 0.090, 0.95)):
        for i in range(6):
            pull = i % 2 == 0
            lay(x, start + i * gap, gnaw(0.082 if pull else 0.064, hard * (1.0 if pull else 0.72), 1.0 if pull else 0.8), 0.62, -0.35)
            lay(x, start + i * gap + 0.05, snap(rng.uniform(0.10, 0.2), 0.16), 1.0, rng.uniform(-0.7, 0))
    lay(x, 1.235, grunt(150, 0.12), 0.9, -0.1)
    # The break runs across it, from the bites on the left to the far side.
    lay(x, 1.99, snap(1.25, 1.0), 1.15, -0.3)
    lay(x, 2.0, kick(1.0), 0.75)
    for at in np.sort(2.0 + 0.66 * rng.beta(1.1, 1.5, 120)):
        across = (at - 2.0) / 0.66
        lay(x, at, snap(np.exp(rng.uniform(np.log(0.13), np.log(0.85)))), rng.uniform(0.10, 0.42) * (1 - 0.45 * across), np.clip(-0.7 + 1.4 * across + rng.normal(0, 0.25), -1, 1))
    # Chips raining down and bouncing.
    for at in 2.35 + rng.gamma(2.2, 0.27, 120):
        if at < 3.9:
            size, side, loud = rng.uniform(0.07, 0.19), rng.uniform(-0.9, 0.9), rng.uniform(0.07, 0.24)
            lay(x, at, fade_ends(wood(size, 0.12, 0.8), 0.0006), loud, side)
            lay(x, at + rng.uniform(0.04, 0.09), fade_ends(wood(size * 0.97, 0.1, 0.7), 0.0006), loud * 0.45, side)
    lay(x, 3.16, quack(), 1.0)
    made["studio"] = polish(small_room(x, 0.5), 0.74)
    return made


# --------------------------------------------------------------------- Save


def save(name, sound, quality):
    data = (np.clip(sound, -1, 1).T * 32767).astype("<i2").tobytes()
    command = ["ffmpeg", "-y", "-loglevel", "error", "-f", "s16le", "-ar", str(RATE), "-ac", "2", "-i", "-"]
    subprocess.run([*command, "-map_metadata", "-1", "-c:a", "libvorbis", "-q:a", str(quality), f"{name}.ogg"], input=data, check=True)
    peak, level = np.abs(sound).max(), 20 * np.log10(np.sqrt((sound**2).mean()))
    print(f"{name:8} {sound.shape[1] / RATE:6.2f} s  {sound.shape[1]:8} samples  peak {peak:.2f}  level {level:.1f} dB")


if __name__ == "__main__":
    for name, sound in effects().items():
        save(name, sound, 4)
