import { open } from "@tauri-apps/plugin-dialog";
import { isFolderPath } from "./folders";

export async function chooseFolders(): Promise<string[]> {
  const picked = await open({
    directory: true,
    multiple: true,
    title: "Add folders",
  });
  if (picked == null) return [];
  const list = Array.isArray(picked) ? picked : [picked];
  return list.filter((path) => typeof path === "string" && isFolderPath(path));
}
