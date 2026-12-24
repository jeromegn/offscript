export default defineEventHandler(event => {
  const { name } = getQuery(event)
  if (!name) {
    setResponseStatus(event, 400)
    return { error: 'Missing name' }
  }
  return { name }
})
