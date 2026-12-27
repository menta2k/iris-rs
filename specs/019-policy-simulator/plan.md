# Implementation Plan: Policy simulator

**Branch**: `019-policy-simulator` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

A new crate runs the generated Lua in an embedded Lua 5.4, with a `kumo` module that records what the policy asks for. The handlers are called in the order kumod calls them.

## Technical Context

**Language**: Rust (stable) | **New dependency**: `mlua` with `lua54`, `vendored` (same family that kumod uses)
**Testing**: unit tests; comparison with real kumod | **Constraints**: no `unsafe` of our own; no `os`, `io`, `package` for the policy

## Constitution Check

II limits on time and memory, III comparison tests, IV `/simulator` in OpenAPI, V policy only read, VI own crate `iris-simulator`, VII saved tests audited, VIII sandbox; no secrets; `routing:read`. No violations.

## Structure

```text
crates/iris-simulator/src/{lib,engine,kumo,message,result}.rs
crates/iris-db/migrations/0034_policy_tests.sql
crates/iris-db/src/repo/policy_tests.rs
crates/iris-api/src/handlers/simulator.rs
frontend/src/pages/tools/Simulator.vue
```
