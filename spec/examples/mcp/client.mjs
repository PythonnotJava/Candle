// Node.js 20+ and @modelcontextprotocol/client 2.6.0
import { Client, StreamableHTTPClientTransport } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";
import { resolve } from "node:path";

const target = process.argv[2];
if (!target) {
    throw new Error("Pass the plant server executable path or its HTTP /mcp URL");
}
const client = new Client(
    { name: "candle-plant-example", version: "1.0.0" },
    { versionNegotiation: { mode: "pin", version: "2026-07-28" } },
);
const token = process.env.CANDLE_MCP_TOKEN;
const transport = /^https?:\/\//.test(target)
    ? new StreamableHTTPClientTransport(new URL(target), {
        requestInit: token ? { headers: { Authorization: `Bearer ${token}` } } : {},
    })
    : new StdioClientTransport({
        command: resolve(target),
        args: ["--transport", "stdio"],
        env: Object.fromEntries(Object.entries(process.env).filter(([k]) => /^(SCIP|CANDLE_SCIP)/i.test(k))),
    });

async function call(name, args) {
    const result = await client.callTool({ name, arguments: args }, {
        onprogress: ({ message, progress, total }) =>
            console.error(`${message} (${progress}/${total})`),
    });
    if (result.isError) {
        throw new Error(result.content.map(item => item.text).join("\n"));
    }
    return result.structuredContent;
}

try {
    await client.connect(transport);
    const { tools } = await client.listTools();
    console.log(tools.map(tool => tool.name).join(", "));
    const model = await call("create_plant", { demand: 15 });
    try {
        console.log(await call("solve_plant", { model }));
        await call("set_machines", { model, count: 3 });
        console.log(await call("solve_plant", { model, threads: 2 }));
        await call("set_machines", { model, count: 0 });
        console.log(await call("solve_plant", { model }));
    } finally {
        await call("close_plant", { model });
    }
} finally {
    await client.close();
}
