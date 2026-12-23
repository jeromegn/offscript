import { greeting } from "./response.ts";
import { delay } from "./timing.ts";

export async function handle(request: Request): Promise<Response> {
    const url = new URL(request.url);
    await delay(1);
    return Response.json(greeting(url.pathname));
}
