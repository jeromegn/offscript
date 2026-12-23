// Forward a POST to the local JSON example without buffering the body.
export default {
    async fetch(request) {
        if (request.method !== "POST") {
            return new Response("Expected POST", { status: 405, headers: { Allow: "POST" } });
        }
        const upstream = await fetch("http://127.0.0.1:8081/", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: request.body,
            signal: request.signal,
        });
        return new Response(upstream.body, {
            status: upstream.status,
            headers: { "content-type": upstream.headers.get("content-type") },
        });
    },
};
