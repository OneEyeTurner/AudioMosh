// A canvas context that draws nothing and writes down what it was asked to draw, so a test can
// check a painter without a browser. Any method a painter calls is recorded by name with its
// arguments; the few that return something return a stand-in.

export interface Call {
  op: string;
  args: unknown[];
}

export interface Recording {
  ctx: CanvasRenderingContext2D;
  calls: Call[];
  /** The calls as one string per call, for comparing two frames. */
  log(): string;
  /** Every number given to a drawing call, and every number in a color string, so a test can see
   * that none was not a number. */
  numbers(): number[];
  clear(): void;
}

export function fakeCanvas(): Recording {
  const calls: Call[] = [];
  const props: Record<string, unknown> = {};
  /** A gradient keeps what made it and its stops, so `raster.test-util.ts` can paint it. */
  const gradient = (kind: string, made: unknown[]) => {
    const stops: [number, string][] = [];
    return { kind, made, stops, addColorStop: (...args: unknown[]) => void (stops.push([args[0] as number, args[1] as string]), calls.push({ op: "addColorStop", args })) };
  };
  const ctx = new Proxy(props, {
    get(_t, key: string) {
      if (key in props) return props[key];
      if (key === "createLinearGradient" || key === "createRadialGradient") {
        return (...args: unknown[]) => {
          calls.push({ op: key, args });
          return gradient(key, args);
        };
      }
      return (...args: unknown[]) => void calls.push({ op: key, args });
    },
    set(_t, key: string, value) {
      props[key] = value;
      calls.push({ op: `set ${key}`, args: [value] });
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
  const text = (c: Call) => `${c.op}(${c.args.map((a) => (typeof a === "number" ? a.toFixed(3) : typeof a === "string" ? a : "·")).join(",")})`;
  return {
    ctx,
    calls,
    log: () => calls.map(text).join("\n"),
    numbers: () =>
      calls.flatMap((c) => c.args.flatMap((a) => (typeof a === "number" ? [a] : typeof a === "string" ? (a.match(/-?[\w.]+/g) ?? []).filter((m) => /^-?\d|^NaN|^Infinity/.test(m)).map(Number) : []))),
    clear: () => void (calls.length = 0),
  };
}
