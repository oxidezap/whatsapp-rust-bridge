/**
 * Binary node codec exports: pure serialization round-trips through the
 * host-loaded entrypoint, including a compressed frame built with node
 * zlib rather than by the codec under test. No client, connection, or
 * account is involved.
 *
 * Run: bun test tests/binary-node-codec.test.ts
 */
import { describe, expect, test } from "bun:test";

const run = (script: string) =>
  Bun.spawnSync([process.execPath, "-e", script], {
    cwd: process.cwd(),
    stdout: "pipe",
    stderr: "pipe",
  });

const host = `
  import { readFileSync } from "node:fs";
  import { initSync, encodeBinaryNode, decodeBinaryNode } from "./dist/host.js";
  initSync({ module: readFileSync("./dist/whatsapp_rust_bridge_bg.wasm") });
`;

describe("binary node codec exports", () => {
  test("round-trips nested nodes, attrs, and byte content", () => {
    const script = `
      ${host}
      const node = {
        tag: "message",
        attrs: { to: "15550000001@s.whatsapp.net", type: "text", id: "B1" },
        content: [
          { tag: "body", attrs: {}, content: "hello" },
          { tag: "bytes", attrs: {}, content: new Uint8Array([1, 2, 3]) },
        ],
      };
      const packed = encodeBinaryNode(node);
      const back = decodeBinaryNode(packed);
      console.log(JSON.stringify({
        tags: [back.tag, back.content[0].tag, back.content[1].tag],
        attrs: back.attrs,
        text: back.content[0].content,
        bytes: [...back.content[1].content],
        formatByte: packed[0],
      }));
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    const out = JSON.parse(result.stdout.toString().trim());
    expect(out.tags).toEqual(["message", "body", "bytes"]);
    expect(out.attrs).toEqual({ to: "15550000001@s.whatsapp.net", type: "text", id: "B1" });
    expect(out.text).toBe("hello");
    expect(out.bytes).toEqual([1, 2, 3]);
    expect(out.formatByte).toBe(0);
  });

  test("decodes a compressed frame built independently of the codec", () => {
    const script = `
      ${host}
      import { deflateSync } from "node:zlib";
      const plain = encodeBinaryNode({ tag: "iq", attrs: { id: "C1" }, content: "x".repeat(64) });
      const compressed = Buffer.concat([Buffer.from([2]), deflateSync(Buffer.from(plain.subarray(1)))]);
      const back = decodeBinaryNode(compressed);
      console.log(back.tag + ":" + back.attrs.id + ":" + back.content.length);
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    expect(result.stdout.toString().trim()).toBe("iq:C1:64");
  });

  test("rejects garbage bytes as an invalid argument", () => {
    const script = `
      ${host}
      try {
        decodeBinaryNode(new Uint8Array([9, 9, 9]));
        console.log("no-throw");
      } catch (error) {
        console.log(String(error?.kind) + ":" + String(error?.field));
      }
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    expect(result.stdout.toString().trim()).toBe("invalid-argument:bytes");
  });

  test("rejects malformed nodes as an invalid argument, not internal", () => {
    const script = `
      ${host}
      for (const bad of [{}, { tag: 5 }]) {
        try {
          encodeBinaryNode(bad);
          console.log("no-throw");
        } catch (error) {
          console.log(String(error?.kind) + ":" + String(error?.field));
        }
      }
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    expect(result.stdout.toString().trim()).toBe("invalid-argument:node\ninvalid-argument:node");
  });
});
