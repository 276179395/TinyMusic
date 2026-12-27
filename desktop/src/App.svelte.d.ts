// tsc 只检查 TypeScript 入口，组件本身由 svelte-check 检查。
import type { Component } from 'svelte';

declare const App: Component;
export default App;
