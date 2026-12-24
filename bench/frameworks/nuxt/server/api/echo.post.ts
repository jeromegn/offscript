export default defineEventHandler(async event => {
  const { name } = await readBody(event)
  setResponseStatus(event, 201)
  setResponseHeader(event, 'x-probe', 'nuxt')
  return { name, id: getRequestHeader(event, 'x-request-id') }
})
