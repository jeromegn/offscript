export function GET(request) {return Response.json({name:new URL(request.url).searchParams.get('name')})}
