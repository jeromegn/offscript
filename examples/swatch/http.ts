// Append to palette.ts to make a standalone HTTP entry.
export default {
  fetch(request: Request): Response {
    if (request.method !== "GET") {
      return new Response("Use GET\n", { status: 405, headers: { allow: "GET" } });
    }
    const path = new URL(request.url).pathname;
    if (path === "/") return new Response("Try /3158df.css or /3158df.json\n");
    const match = /^\/([0-9a-fA-F]{6})\.(css|json)$/.exec(path);
    if (!match?.[1]) return new Response("Unknown palette\n", { status: 404 });
    const { colors, css } = swatch(match[1]);
    const styles = match[2] === "css";
    return new Response(styles ? css : JSON.stringify(colors), {
      headers: {
        "content-type": styles ? "text/css; charset=utf-8" : "application/json",
        "cache-control": "public, max-age=3600",
      },
    });
  },
};
