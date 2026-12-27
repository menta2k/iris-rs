// Flat ESLint config (ESLint 9) for the Vue 3 + TypeScript frontend.
import js from '@eslint/js'
import ts from 'typescript-eslint'
import vue from 'eslint-plugin-vue'
import globals from 'globals'

export default ts.config(
  {
    ignores: ['build/**', '**/*.min.js', 'test-results/**', 'playwright-report/**', 'dist/**', 'node_modules/**', 'coverage/**', '*.config.*', 'src/api/**'],
  },
  js.configs.recommended,
  ...ts.configs.recommended,
  ...vue.configs['flat/essential'],
  {
    // .vue <script> blocks are parsed as TypeScript.
    files: ['**/*.vue'],
    languageOptions: { parserOptions: { parser: ts.parser } },
  },
  {
    languageOptions: {
      globals: { ...globals.browser },
    },
    rules: {
      // Route-level page/view components are conventionally single-word
      // (Dashboard, Login, Users, …); the multi-word rule guards against
      // HTML-element name collisions, which top-level views don't have.
      'vue/multi-word-component-names': 'off',
    },
  },
)
