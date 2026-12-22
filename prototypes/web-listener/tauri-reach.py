# tauri-reach.py <app/src>: every .svelte file under it, and whether it reaches @tauri-apps through
# its imports, followed through relative .ts, .js and .svelte modules. Type-only imports are
# erased at build time and do not count.
import os, re, sys
ROOT = os.path.abspath(sys.argv[1])
IMP = re.compile(r'''(?:import|export)\s[^'"]*?from\s*['"]([^'"]+)['"]|import\s*\(\s*['"]([^'"]+)['"]\s*\)|import\s*['"]([^'"]+)['"]''')
def resolve(base, spec):
    p = os.path.normpath(os.path.join(os.path.dirname(base), spec))
    for c in (p, p + '.ts', p + '.js', p + '.svelte', os.path.join(p, 'index.ts')):
        if os.path.isfile(c):
            return c
    return None
memo = {}
def reaches(f, stack=()):
    if f in memo:
        return memo[f]
    if f in stack:
        return False
    src = open(f, encoding='utf-8').read()
    hit = False
    for m in IMP.finditer(src):
        if re.match(r'(?:import|export)\s+type\s', m.group(0)):
            continue
        spec = next(g for g in m.groups() if g)
        if spec.startswith('@tauri-apps/'):
            hit = True
        elif spec.startswith('.'):
            r = resolve(f, spec)
            if r and reaches(r, stack + (f,)):
                hit = True
        if hit:
            break
    memo[f] = hit
    return hit
files = sorted(os.path.join(d, n) for d, _, ns in os.walk(ROOT) for n in ns if n.endswith('.svelte'))
free = [f for f in files if not reaches(f)]
direct = [f for f in files if re.search(r'''['"]@tauri-apps/''', open(f).read())]
print(f'{len(files)} .svelte files; {len(files) - len(free)} reach @tauri-apps through their imports; {len(free)} do not')
print('free:', ' '.join(os.path.relpath(f, ROOT) for f in free))
