// A single seed produces eleven CSS colors. The middle stop stays exact.
function palette(seed: string): string[] {
  const value = seed.replace(/^#/, "");
  if (!/^[a-fA-F0-9]{6}$/.test(value)) {
    throw new Error("Use a six-digit hex color such as #3158df");
  }

  const rgb = [0, 2, 4].map(i => parseInt(value.slice(i, i + 2), 16));
  const weights = [0.94, 0.85, 0.7, 0.5, 0.25, 0, -0.14, -0.28, -0.43, -0.58, -0.74];
  return weights.map(weight => {
    const target = weight > 0 ? 255 : 0;
    return "#" + rgb.map(channel => {
      const mixed = Math.round(channel + (target - channel) * Math.abs(weight));
      return mixed.toString(16).padStart(2, "0");
    }).join("");
  });
}

function stylesheet(colors: string[]): string {
  const stops = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950];
  const declarations = colors.map((color, i) => `  --accent-${stops[i]}: ${color};`);
  return [":root {", ...declarations, "}", ""].join("\n");
}

function swatch(seed: string) {
  const colors = palette(seed);
  return { colors, css: stylesheet(colors) };
}
