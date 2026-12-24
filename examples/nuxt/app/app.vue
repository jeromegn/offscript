<script setup>
const route = useRoute()
const message = ref('Call API')
async function greet() {
  const data = await $fetch('/api/greet', { query: { name: 'Browser' } })
  message.value = 'Hello ' + data.name
}
</script>
<template>
  <main>
    <h1>Hello {{ route.query.name || 'world' }}</h1>
    <button @click="greet">{{ message }}</button>
  </main>
</template>
