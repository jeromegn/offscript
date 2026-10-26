// ferroscript serve examples/http/hello.ts --mode js
serve(async function (request: Request): Promise<Response> {
    const url = new URL(request.url);
    await new Promise<void>(function (resolve) {
        setTimeout(resolve, 1);
    });
    return Response.json({ hello: "world", path: url.pathname });
});
