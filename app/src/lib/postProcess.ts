// SPDX-License-Identifier: AGPL-3.0-or-later
// Potwierdzenie skryptów przetwarzania końcowego przed zapisem lub wysyłką G-code.
import { ask } from "@tauri-apps/plugin-dialog";
import { api } from "./api";
import { t } from "./i18n.svelte";

/** Czy można zapisać / wysłać G-code: brak skryptów, skrypty już zatwierdzone albo
 *  użytkownik właśnie je potwierdził (raz dla danego tekstu skryptów). */
export async function confirmPostProcess(): Promise<boolean> {
  const check = await api.postProcessCheck();
  if (!check || check.approved) return true;
  const ok = await ask(
    `${t("The configuration contains post-processing scripts that were not typed in this app (they come from a system, imported or restored preset). They run programs on this computer with your permissions:")}\n\n${check.script}\n\n${t("Run them only if you trust their source. Allow these scripts?")}`,
    {
      title: t("Post-processing scripts"),
      kind: "warning",
      okLabel: t("Allow and run"),
      cancelLabel: t("Cancel"),
    },
  );
  if (!ok) return false;
  await api.approvePostProcess(check.script);
  return true;
}
