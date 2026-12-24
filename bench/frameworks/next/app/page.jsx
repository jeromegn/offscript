export default async function Page({searchParams}) {
  const { name } = await searchParams;
  return <h1>{'Hello ' + (name ?? 'world')}</h1>
}
