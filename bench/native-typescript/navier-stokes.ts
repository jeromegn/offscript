/*
 * Derived from Zoo/Octane NavierStokes, revision
 * a17d4e0aabe52719fab1074f4b566d16d08a563c.
 * Copyright 2013 the V8 project authors. All rights reserved.
 * Copyright 2009 Oliver Hunt <http://nerget.com>
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software.
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

// Fixed Zoo configuration: 128 x 128 cells, one-cell border, 20 iterations,
// dt=0.1. The field arrays have STRIDE*STRIDE entries. Closures/methods are expressed
// as direct functions and explicit state. See README for comparison controls.
const WIDTH = 128;
const HEIGHT = 128;
const STRIDE = WIDTH + 2;
const SIZE = STRIDE * (HEIGHT + 2);
const ITERATIONS = 20;
const DT = 0.1;
type Simulation = {
    readonly dens: Float64Array;
    readonly densPrev: Float64Array;
    readonly u: Float64Array;
    readonly uPrev: Float64Array;
    readonly v: Float64Array;
    readonly vPrev: Float64Array;
    readonly control: Float64Array;
};

function setup(): Simulation {
    const control = new Float64Array(4);
    control[2] = 5;
    return {
        dens: new Float64Array(SIZE), densPrev: new Float64Array(SIZE),
        u: new Float64Array(SIZE), uPrev: new Float64Array(SIZE),
        v: new Float64Array(SIZE), vPrev: new Float64Array(SIZE),
        control: control
    };
}

function addFields(x: Float64Array, s: Float64Array, dt: number): void {
    for (let i = 0; i < x.length; ++i) {
        x[i] += dt * s[i];
    }
}

function setBound(b: number, x: Float64Array): void {
    if (b === 1) {
        for (let i = 1; i <= WIDTH; i++) {
            x[i] = x[i + STRIDE];
            x[i + 129 * STRIDE] = x[i + WIDTH * STRIDE];
        }
        for (let j = 1; j <= HEIGHT; j++) {
            x[j * STRIDE] = -x[1 + j * STRIDE];
            x[129 + j * STRIDE] = -x[WIDTH + j * STRIDE];
        }
    } else if (b === 2) {
        for (let i = 1; i <= WIDTH; i++) {
            x[i] = -x[i + STRIDE];
            x[i + 129 * STRIDE] = -x[i + WIDTH * STRIDE];
        }
        for (let j = 1; j <= HEIGHT; j++) {
            x[j * STRIDE] = x[1 + j * STRIDE];
            x[129 + j * STRIDE] = x[WIDTH + j * STRIDE];
        }
    } else {
        for (let i = 1; i <= WIDTH; i++) {
            x[i] = x[i + STRIDE];
            x[i + 129 * STRIDE] = x[i + WIDTH * STRIDE];
        }
        for (let j = 1; j <= HEIGHT; j++) {
            x[j * STRIDE] = x[1 + j * STRIDE];
            x[129 + j * STRIDE] = x[WIDTH + j * STRIDE];
        }
    }
    x[0] = 0.5 * (x[1] + x[STRIDE]);
    x[16770] = 0.5 * (x[16771] + x[16640]);
    x[129] = 0.5 * (x[WIDTH] + x[259]);
    x[16899] = 0.5 * (x[16898] + x[16769]);
}

function linearSolve(b: number, x: Float64Array, x0: Float64Array, a: number, c: number): void {
    if (a === 0 && c === 1) {
        for (let j = 1; j <= HEIGHT; j++) {
            for (let i = 1; i <= WIDTH; i++) {
                const at = j * STRIDE + i;
                x[at] = x0[at];
            }
        }
        setBound(b, x);
    } else {
        const invC = 1 / c;
        for (let k = 0; k < ITERATIONS; k++) {
            for (let j = 1; j <= HEIGHT; j++) {
                let lastX = x[j * STRIDE];
                for (let i = 1; i <= WIDTH; i++) {
                    const at = j * STRIDE + i;
                    lastX = (x0[at] + a * (lastX + x[at + 1] + x[at - STRIDE] + x[at + STRIDE])) * invC;
                    x[at] = lastX;
                }
            }
            setBound(b, x);
        }
    }
}

function diffuse(b: number, x: Float64Array, x0: Float64Array, dt: number): void {
    const a = 0;
    linearSolve(b, x, x0, a, 1 + 4 * a);
}

function linearSolve2(x: Float64Array, x0: Float64Array, y: Float64Array, y0: Float64Array, a: number, c: number): void {
    if (a === 0 && c === 1) {
        for (let j = 1; j <= HEIGHT; j++) {
            for (let i = 1; i <= WIDTH; i++) {
                const at = j * STRIDE + i;
                x[at] = x0[at];
                y[at] = y0[at];
            }
        }
        setBound(1, x);
        setBound(2, y);
    } else {
        const invC = 1 / c;
        for (let k = 0; k < ITERATIONS; k++) {
            for (let j = 1; j <= HEIGHT; j++) {
                let lastX = x[j * STRIDE];
                let lastY = y[j * STRIDE];
                for (let i = 1; i <= WIDTH; i++) {
                    const at = j * STRIDE + i;
                    // Keep the upstream X/Y indexing asymmetry and write order.
                    lastX = (x0[at] + a * (lastX + x[at] + x[at - 131] + x[at + 129])) * invC;
                    x[at] = lastX;
                    lastY = (y0[at] + a * (lastY + y[at + 1] + y[at - STRIDE] + y[at + STRIDE])) * invC;
                    y[at] = lastY;
                }
            }
            setBound(1, x);
            setBound(2, y);
        }
    }
}

function diffuse2(x: Float64Array, x0: Float64Array, y: Float64Array, y0: Float64Array, dt: number): void {
    const a = 0;
    linearSolve2(x, x0, y, y0, a, 1 + 4 * a);
}

function advect(b: number, d: Float64Array, d0: Float64Array, u: Float64Array, v: Float64Array, dt: number): void {
    const Wdt0 = dt * WIDTH;
    const Hdt0 = dt * HEIGHT;
    for (let j = 1; j <= HEIGHT; j++) {
        for (let i = 1; i <= WIDTH; i++) {
            const pos = j * STRIDE + i;
            let x = i - Wdt0 * u[pos];
            let y = j - Hdt0 * v[pos];
            if (x < 0.5) { x = 0.5; } else if (x > WIDTH + 0.5) { x = WIDTH + 0.5; }
            const i0 = x | 0;
            const i1 = i0 + 1;
            if (y < 0.5) { y = 0.5; } else if (y > HEIGHT + 0.5) { y = HEIGHT + 0.5; }
            const j0 = y | 0;
            const j1 = j0 + 1;
            const s1 = x - i0;
            const s0 = 1 - s1;
            const t1 = y - j0;
            const t0 = 1 - t1;
            const row1 = j0 * STRIDE;
            const row2 = j1 * STRIDE;
            d[pos] = s0 * (t0 * d0[i0 + row1] + t1 * d0[i0 + row2]) + s1 * (t0 * d0[i1 + row1] + t1 * d0[i1 + row2]);
        }
    }
    setBound(b, d);
}

function project(u: Float64Array, v: Float64Array, p: Float64Array, div: Float64Array): void {
    const h = -0.5 / Math.sqrt(WIDTH * WIDTH);
    for (let j = 1; j <= HEIGHT; j++) {
        for (let i = 1; i <= WIDTH; i++) {
            const at = j * STRIDE + i;
            div[at] = h * (u[at + 1] - u[at - 1] + v[at + STRIDE] - v[at - STRIDE]);
            p[at] = 0;
        }
    }
    setBound(0, div);
    setBound(0, p);
    linearSolve(0, p, div, 1, 4);
    const wScale = 0.5 * WIDTH;
    const hScale = 0.5 * WIDTH;
    for (let j = 1; j <= HEIGHT; j++) {
        for (let i = 1; i <= WIDTH; i++) {
            const at = j * STRIDE + i;
            u[at] = u[at] - wScale * (p[at + 1] - p[at - 1]);
            v[at] = v[at] - hScale * (p[at + STRIDE] - p[at - STRIDE]);
        }
    }
    setBound(1, u);
    setBound(2, v);
}

function densityStep(x: Float64Array, x0: Float64Array, u: Float64Array, v: Float64Array, dt: number): void {
    addFields(x, x0, dt);
    let swap = x0; x0 = x; x = swap;
    diffuse(0, x, x0, dt);
    swap = x0; x0 = x; x = swap;
    advect(0, x, x0, u, v, dt);
}

function velocityStep(u: Float64Array, v: Float64Array, u0: Float64Array, v0: Float64Array, dt: number): void {
    addFields(u, u0, dt);
    addFields(v, v0, dt);
    // Local reference swaps follow the original solver's structure.
    let swap = u0; u0 = u; u = swap;
    swap = v0; v0 = v; v = swap;
    diffuse2(u, u0, v, v0, dt);
    project(u, v, u0, v0);
    swap = u0; u0 = u; u = swap;
    swap = v0; v0 = v; v = swap;
    advect(1, u, u0, u0, v0, dt);
    advect(2, v, v0, u0, v0, dt);
    project(u, v, u0, v0);
}

function addPoints(d: Float64Array, u: Float64Array, v: Float64Array): void {
    const n = 64;
    for (let i = 1; i <= 64; i++) {
        const a = (i + 1) + (i + 1) * STRIDE;
        u[a] = n; v[a] = n; d[a] = 5;
        const b = (i + 1) + (n - i + 1) * STRIDE;
        u[b] = -n; v[b] = -n; d[b] = 20;
        const c = (WIDTH - i + 1) + (n + i + 1) * STRIDE;
        u[c] = -n; v[c] = -n; d[c] = 30;
    }
}

function densityChecksum(s: Simulation): number {
    let result = 0;
    for (let i = 7000; i < 7100; i++) {
        result += (s.dens[i] * 10) | 0;
    }
    return result;
}

function step(s: Simulation): number {
    for (let i = 0; i < s.u.length; ++i) {
        s.uPrev[i] = 0; s.vPrev[i] = 0; s.densPrev[i] = 0;
    }
    if (s.control[1] === 0) {
        addPoints(s.densPrev, s.uPrev, s.vPrev);
        s.control[1] = s.control[2];
        s.control[2]++;
    } else {
        --s.control[1];
    }
    velocityStep(s.u, s.v, s.uPrev, s.vPrev, DT);
    densityStep(s.dens, s.densPrev, s.u, s.v, DT);
    ++s.control[0];
    if (s.control[0] === 15) {
        // A nonzero result fails validation in both native and JS harnesses.
        s.control[3] = densityChecksum(s) - 77;
    }
    return s.control[3];
}

// Inspection is outside timing. This entry permits arbitrary host numbers,
// converts to an integer, and guards each range before accessing the buffers.
function inspect(s: Simulation, index: number): number {
    const at = index | 0;
    let value = 0;
    if (at >= 0 && at < SIZE) { value = s.dens[at]; }
    if (at >= SIZE && at < 33800) { value = s.densPrev[at - SIZE]; }
    if (at >= 33800 && at < 50700) { value = s.u[at - 33800]; }
    if (at >= 50700 && at < 67600) { value = s.uPrev[at - 50700]; }
    if (at >= 67600 && at < 84500) { value = s.v[at - 67600]; }
    if (at >= 84500 && at < 101400) { value = s.vPrev[at - 84500]; }
    if (at >= 101400 && at < 101404) { value = s.control[at - 101400]; }
    return value;
}
