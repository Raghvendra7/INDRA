const vscode = require("vscode");
const { spawn } = require("child_process");

let clientProc = null;

function activate(context) {
  const cfg = vscode.workspace.getConfiguration("indra");
  const serverPath = cfg.get("serverPath") || "indra";

  clientProc = spawn(serverPath, ["lsp"], { stdio: ["pipe", "pipe", "pipe"] });
  clientProc.on("error", (err) => {
    vscode.window.showWarningMessage(`Failed to start indra lsp: ${err.message}`);
  });

  context.subscriptions.push(
    vscode.debug.registerDebugAdapterDescriptorFactory("indra", {
      createDebugAdapterDescriptor() {
        return new vscode.DebugAdapterExecutable(serverPath, ["dap"]);
      },
    }),
    vscode.commands.registerCommand("indra.runTest", (uri, fnName) => {
      const term = vscode.window.createTerminal("IND-RA Test");
      term.show();
      const target = uri ? vscode.Uri.parse(uri).fsPath : "";
      const filter = fnName ? ` # ${fnName}` : "";
      term.sendText(`${serverPath} test "${target}"${filter}`);
    }),
    vscode.commands.registerCommand("indra.runMain", (uri) => {
      const term = vscode.window.createTerminal("IND-RA Run");
      term.show();
      const target = uri ? vscode.Uri.parse(uri).fsPath : "";
      term.sendText(`${serverPath} run "${target}"`);
    })
  );
}

function deactivate() {
  if (clientProc) {
    clientProc.kill();
    clientProc = null;
  }
}

module.exports = { activate, deactivate };

