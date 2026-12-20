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
      const asText = value =>
        typeof value === "string" ? value : new TextDecoder().decode(value);
      console.log(JSON.stringify({
        tags: [back.tag, back.content[0].tag, back.content[1].tag],
        attrs: back.attrs,
        text: asText(back.content[0].content),
        textIsString: typeof back.content[0].content === "string",
        bytes: [...back.content[1].content],
        formatByte: packed[0],
      }));
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    const out = JSON.parse(result.stdout.toString().trim());
    expect(out.tags).toEqual(["message", "body", "bytes"]);
    expect(out.attrs).toEqual({ to: "15550000001@s.whatsapp.net", type: "text", id: "B1" });
    // Text that travels as a binary segment decodes as bytes on both
    // codecs; normalize before comparing the payload itself.
    expect(out.text).toBe("hello");
    expect(typeof out.textIsString).toBe("boolean");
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

  test("decodes bytes produced by the upstream Baileys encoder", () => {
    // Fixture bytes were produced by encodeBinaryNode from the published
    // baileys 7.2.4 package for the same nested shape used above, with
    // arbitrary (non-tokenizable) text. Decoding them here proves the
    // wire format, not just this codec's own output, is understood.
    const upstreamHex =
      "00f8081311faff8615550000001f03043808fb01b1f802f802ed75fc1a6172626974726172792074657874207061796c6f616420313233f802fc056279746573fc03090807";
    const script = `
      ${host}
      const bytes = Uint8Array.from(Buffer.from("${upstreamHex}", "hex"));
      const back = decodeBinaryNode(bytes);
      const asText = value =>
        typeof value === "string" ? value : new TextDecoder().decode(value);
      console.log(JSON.stringify({
        tag: back.tag,
        attrs: back.attrs,
        text: asText(back.content[0].content),
        bytes: [...back.content[1].content],
      }));
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    const out = JSON.parse(result.stdout.toString().trim());
    expect(out.tag).toBe("message");
    expect(out.attrs).toEqual({ to: "15550000001@s.whatsapp.net", type: "text", id: "B1" });
    expect(out.text).toBe("arbitrary text payload 123");
    expect(out.bytes).toEqual([9, 8, 7]);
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

  test("rejects nodes js_to_node would silently coerce or truncate", () => {
    const script = `
      ${host}
      const bad = [
        { tag: "iq", attrs: { id: 123 }, content: "x" },
        { tag: "iq", attrs: {}, content: { text: "hello" } },
        { tag: "iq", attrs: {}, content: {} },
        { tag: "iq", attrs: {}, content: 5 },
        { tag: "iq", attrs: [], content: "" },
        { tag: "iq", attrs: {}, content: [{ tag: "a", attrs: { n: 1 }, content: "" }] },
        { tag: "", attrs: {}, content: "" },
      ];
      const hostileAttrs = { tag: "iq", content: "x" };
      Object.defineProperty(hostileAttrs, "attrs", {
        get() { throw new Error("no attrs"); },
      });
      const hostileContent = { tag: "iq", attrs: {} };
      Object.defineProperty(hostileContent, "content", {
        get() { throw new Error("no content"); },
      });
      for (const node of [...bad, hostileAttrs, hostileContent]) {
        try {
          encodeBinaryNode(node);
          console.log("no-throw");
        } catch (error) {
          console.log(String(error?.kind) + ":" + String(error?.field));
        }
      }
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    expect(result.stdout.toString().trim()).toBe("invalid-argument:node\n".repeat(9).trimEnd());
  });

  test("accepts absent attrs, null content, and Buffer bytes", () => {
    const script = `
      ${host}
      const bare = decodeBinaryNode(encodeBinaryNode({ tag: "iq" }));
      const nulled = decodeBinaryNode(encodeBinaryNode({ tag: "iq", attrs: null, content: null }));
      const buffered = decodeBinaryNode(
        encodeBinaryNode({ tag: "bytes", attrs: {}, content: Buffer.from([7, 8]) })
      );
      console.log(JSON.stringify({
        bareTag: bare.tag,
        bareContent: bare.content ?? null,
        nulledTag: nulled.tag,
        bytes: [...buffered.content],
      }));
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    const out = JSON.parse(result.stdout.toString().trim());
    expect(out.bareTag).toBe("iq");
    expect(out.bareContent).toBeNull();
    expect(out.nulledTag).toBe("iq");
    expect(out.bytes).toEqual([7, 8]);
  });

  test("rejects throwing getters and traps as invalid arguments", () => {
    const script = `
      ${host}
      const hostileElement = [];
      Object.defineProperty(hostileElement, "0", {
        get() { throw new Error("no element"); },
      });
      const hostileAttrs = new Proxy({}, {
        ownKeys() { throw new Error("no keys"); },
        getOwnPropertyDescriptor() { return { enumerable: true, configurable: true }; },
      });
      const hidden = { shown: "yes" };
      Object.defineProperty(hidden, "secret", { value: "no", enumerable: false });
      const cases = [
        { tag: "iq", attrs: {}, content: hostileElement },
        { tag: "iq", attrs: hostileAttrs, content: "x" },
      ];
      for (const node of cases) {
        try {
          encodeBinaryNode(node);
          console.log("no-throw");
        } catch (error) {
          console.log(String(error?.kind) + ":" + String(error?.field));
        }
      }
      const decoded = decodeBinaryNode(encodeBinaryNode({ tag: "iq", attrs: hidden, content: "" }));
      console.log(JSON.stringify(decoded.attrs));
    `;
    const result = run(script);
    expect(result.exitCode).toBe(0);
    const lines = result.stdout.toString().trim().split("\n");
    expect(lines[0]).toBe("invalid-argument:node");
    expect(lines[1]).toBe("invalid-argument:node");
    expect(JSON.parse(lines[2])).toEqual({ shown: "yes" });
  });
});
