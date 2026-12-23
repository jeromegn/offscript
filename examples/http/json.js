export default {
    async fetch(request) {
        if (request.method !== "POST") {
            return new Response("Send a JSON POST request.", {
                status: 405,
                headers: { Allow: "POST" },
            });
        }

        const data = await request.json().catch(() => null);
        if (typeof data?.name !== "string") {
            return new Response("Expected a name.", { status: 400 });
        }
        return Response.json({ greeting: `Hello, ${data.name}!` }, {
            headers: { "content-type": "application/json" },
        });
    },
};
