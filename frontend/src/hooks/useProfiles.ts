import { useCallback, useEffect, useState } from "react"
import type { AccessUser, AdminStats, CategoryNode, CategorySuggestion, Config, SavedProfile } from "../types"
import type { Request } from "./useSession"

export function useProfiles(request: Request, token: string | undefined, open: boolean) {
  const [profiles, setProfiles] = useState<SavedProfile[]>([])
  const [issue, setIssue] = useState(false)
  const [categories, setCategories] = useState<CategoryNode[]>([])
  useEffect(() => {
    if (!token || !open) return
    let cancelled = false
    request<{ categories: CategoryNode[] }>("/api/categories", token)
      .then((value) => { if (!cancelled) setCategories(value.categories) })
      .catch(() => { /* picker falls back to auto-suggestion only */ })
    return () => { cancelled = true }
  }, [request, token, open])

  const suggestCategory = useCallback(async (q: string): Promise<CategorySuggestion | null> => {
    if (!token) return null
    try {
      return await request<CategorySuggestion>(`/api/categories/suggest?q=${encodeURIComponent(q)}`, token)
    } catch {
      return null
    }
  }, [request, token])
  async function listAccessUsers(): Promise<AccessUser[]> {
    const result = await request<{ users: AccessUser[] }>("/api/access/users", token ?? "")
    return result.users
  }

  async function setUserAccess(userId: number, access: boolean): Promise<void> {
    await request(access ? "/api/access/grant" : "/api/access/revoke", token ?? "", {
      method: "POST",
      body: JSON.stringify({ user_id: userId }),
    })
  }

  async function loadAdminStats(): Promise<AdminStats> {
    return request<AdminStats>("/api/admin/stats", token ?? "")
  }

  const reloadProfiles = useCallback(async (signal?: AbortSignal) => {
    if (!token) return
    const value = await request<{ profiles: SavedProfile[] }>("/api/profiles", token, { signal })
    if (!signal?.aborted) { setProfiles(value.profiles ?? []); setIssue(false) }
  }, [request, token])

  async function saveProfile(name: string, config: Config): Promise<void> {
    if (!token) return
    await request("/api/profiles", token, { method: "POST", body: JSON.stringify({ name, config }) })
    await reloadProfiles()
  }

  async function deleteProfile(id: number): Promise<void> {
    if (!token) return
    await request(`/api/profiles/${id}`, token, { method: "DELETE" })
    await reloadProfiles()
  }

  useEffect(() => {
    if (!open) return
    const controller = new AbortController()
    void reloadProfiles(controller.signal).catch(() => { if (!controller.signal.aborted) setIssue(true) })
    return () => controller.abort()
  }, [open, reloadProfiles])

  return { savedProfiles: profiles, categories, profileIssue: issue, onSuggestCategory: suggestCategory,
    onListUsers: listAccessUsers, onSetAccess: setUserAccess, onLoadStats: loadAdminStats,
    onSaveProfile: saveProfile, onDeleteProfile: deleteProfile }
}
