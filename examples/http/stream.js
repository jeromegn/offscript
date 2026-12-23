export default {
    fetch() {
        const encoder = new TextEncoder();
        let next = 1;
        const stream = new ReadableStream({
            pull(controller) {
                controller.enqueue(encoder.encode(`Chunk ${next}\n`));
                if (++next > 5) controller.close();
            },
        });
        return new Response(stream, { headers: { "content-type": "text/plain" } });
    },
};
