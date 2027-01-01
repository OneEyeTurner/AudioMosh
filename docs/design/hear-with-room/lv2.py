import sys, numpy as np, subprocess
def read(p):
    if p.endswith('.f32'): return np.fromfile(p, dtype=np.float32).reshape(-1, 2)
    raw = subprocess.run(['sox', p, '-t', 'f32', '-r', '48000', '-c', '2', '-'], capture_output=True).stdout
    return np.frombuffer(raw, dtype=np.float32).reshape(-1, 2)
db = lambda x: 20*np.log10(max(x, 1e-12))
for p in sys.argv[1:]:
    a = read(p)[:, 0].astype(np.float64); n = 48000; rows = []
    for s in range(len(a)//n):
        w = a[s*n:(s+1)*n]; sp = np.abs(np.fft.rfft(w*np.blackman(n))); k = 440
        tone = np.sqrt((sp[k-4:k+5]**2).sum()); rest = np.sqrt(max((sp**2).sum() - tone**2, 0))
        rows.append((s, db(np.abs(w).max()), db(tone/max(rest, 1e-15))))
    print(p); print('  sec  peakdB  tone/rest dB'); 
    print('\n'.join(f'  {s:3d} {pk:7.1f} {tr:7.1f}' for s, pk, tr in rows))
