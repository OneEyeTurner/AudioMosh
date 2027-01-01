import sys, numpy as np, subprocess
def read(p, ch):
    raw = subprocess.run(['sox', p, '-t', 'f32', '-'], capture_output=True).stdout
    return np.frombuffer(raw, dtype=np.float32).reshape(-1, ch).astype(np.float64)
def lag(ref, sig, maxlag=72000):
    n = len(ref); F = np.fft.rfft(ref, 2*n); G = np.fft.rfft(sig, 2*n)
    cc = np.fft.irfft(np.conj(F)*G); c = np.concatenate([cc[-maxlag:], cc[:maxlag]]); k = int(np.argmax(np.abs(c)))
    second = np.abs(np.delete(c, range(max(k-48, 0), k+48))).max()
    return (k-maxlag)/48.0, np.abs(c[k])/ (np.linalg.norm(ref)*np.linalg.norm(sig)+1e-12), second/np.abs(c[k])
p, ch = sys.argv[1], int(sys.argv[2]); pairs = [tuple(map(int, x.split(':'))) for x in sys.argv[3:]]
a = read(p, ch); W = 4*48000
for (r, s) in pairs:
    out = []
    for st in range(8*48000, len(a)-W, W):
        ms, co, sec = lag(a[st:st+W, r], a[st:st+W, s]); out.append((ms, co, sec))
    ms = np.array([o[0] for o in out])
    print(f'ch{s} after ch{r}: median {np.median(ms):.1f} ms, min {ms.min():.1f}, max {ms.max():.1f}, windows {len(ms)}, corr {np.median([o[1] for o in out]):.2f}, next-peak ratio {np.max([o[2] for o in out]):.2f}')
