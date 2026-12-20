#!/usr/bin/env python3
"""テスト用の原音（16bit WAV）を作る: gen_signals.py 出力先"""
import math, random, struct, sys, wave

def write(path, rate, chans):
    n = len(chans[0])
    with wave.open(path, 'wb') as w:
        w.setnchannels(len(chans)); w.setsampwidth(2); w.setframerate(rate)
        buf = bytearray()
        for i in range(n):
            for c in chans:
                buf += struct.pack('<h', max(-32767, min(32767, int(c[i] * 32767))))
        w.writeframes(bytes(buf))

def music(rate, secs, seed):
    """和音・打楽器・クリック（短い窓と TNS を誘う）。左右で中身を変える"""
    rnd = random.Random(seed)
    n = int(rate * secs)
    L = [0.0] * n; R = [0.0] * n
    chords = [[220, 277.18, 329.63], [196, 246.94, 293.66], [174.61, 220, 261.63], [164.81, 207.65, 246.94]]
    beat = int(rate * 0.5)
    for b in range(n // beat):
        st = b * beat
        ch = chords[(b // 2) % 4]
        for k, f in enumerate(ch):
            pan = 0.2 + 0.3 * k
            for h in range(1, 7):
                fh = f * h * (1 + 0.0007 * h * h)
                if fh > rate / 2 - 500: break
                a = 0.09 / h
                ph = rnd.random() * 6.28
                d = 1.5 + h * 0.8
                for i in range(beat):
                    v = a * math.exp(-d * i / rate) * math.sin(2 * math.pi * fh * i / rate + ph)
                    L[st + i] += v * (1 - pan); R[st + i] += v * pan
        # 打楽器（雑音の立ち上がり）
        if b % 2 == 1:
            for i in range(int(rate * 0.12)):
                v = 0.45 * math.exp(-40 * i / rate) * (rnd.random() * 2 - 1)
                L[st + i] += v; R[st + i] += v * 0.8
        # クリック
        for q in range(4):
            p = st + q * beat // 4 + beat // 8
            for i in range(40):
                v = 0.6 * (1 - i / 40) * (1 if i % 2 else -1)
                if p + i < n: L[p + i] += v; R[p + i] -= v * 0.5
    # 高域の雑音（広がり）
    for i in range(n):
        e = 0.01 * (1 + math.sin(i / rate * 3))
        L[i] += e * (rnd.random() - 0.5); R[i] += e * (rnd.random() - 0.5)
    return L, R

def sweep(rate, secs, f0=20.0, f1=20000.0):
    n = int(rate * secs)
    k = math.log(f1 / f0) / secs
    out = []
    for i in range(n):
        t = i / rate
        out.append(0.5 * math.sin(2 * math.pi * f0 * (math.exp(k * t) - 1) / k))
    return out

def noise(rate, secs, seed):
    """帯域ごとに強さが変わる雑音と、ゆっくりの正弦波（低いビットレートで PNS・IS を誘う）"""
    rnd = random.Random(seed)
    n = int(rate * secs)
    L = []; R = []
    a = b = 0.0
    for i in range(n):
        w = rnd.random() - 0.5
        a = 0.97 * a + w * 0.15
        b = b * 0.5 + (rnd.random() - 0.5) * 0.1
        s = 0.3 * math.sin(2 * math.pi * 440 * i / rate)
        env = 0.5 + 0.5 * math.sin(i / rate * 2)
        L.append(s + env * (a + b)); R.append(0.9 * s + env * (a - b) * 0.9)
    return L, R

out = sys.argv[1]
for rate in (44100, 48000):
    k = rate // 1000
    L, R = music(rate, 6, rate)
    write(f'{out}/music{k}_st.wav', rate, [L, R])
    write(f'{out}/music{k}_mono.wav', rate, [[(l + r) * 0.5 for l, r in zip(L, R)]])
    s = sweep(rate, 5)
    write(f'{out}/sweep{k}_mono.wav', rate, [s])
    write(f'{out}/sweep{k}_st.wav', rate, [s, sweep(rate, 5, 30.0, 15000.0)])
L, R = noise(44100, 5, 1)
write(f'{out}/noise44_st.wav', 44100, [L, R])
