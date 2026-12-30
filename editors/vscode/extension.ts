// Runs `dsn lsp`, which does all the work.
import { window, workspace } from "vscode"
import { LanguageClient } from "vscode-languageclient/node"

let client: LanguageClient | undefined

export async function activate(): Promise<void> {
  const command = workspace.getConfiguration("dsn").get("path", "dsn")
  client = new LanguageClient(
    "dsn",
    "DSN",
    { command, args: ["lsp"] },
    { documentSelector: [{ language: "dsn" }] },
  )
  try {
    await client.start()
  } catch {
    client = undefined
    void window.showErrorMessage(
      `La commande ${command} ne démarre pas. Installez dsn-validator, ou indiquez son chemin dans le réglage dsn.path, puis rechargez la fenêtre.`,
    )
  }
}

export async function deactivate(): Promise<void> {
  await client?.stop()
}
