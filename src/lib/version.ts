export function cmpVersion(a: string, b: string): number {
  const pa = a.split(".").map((x) => parseInt(x, 10) || 0);
  const pb = b.split(".").map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/**
 * 判断远程公告是否仍值得展示：
 * - 公告带 announcementVersion 时，客户端版本 >= 该版本即视为过期公告，不显示；
 * - 兼容旧配置：从公告文本里提取第一个 v1.2.3，若客户端不低于它也不显示。
 */
export function shouldShowAnnouncement(
  announcement: string | null | undefined,
  announcementVersion: string | null | undefined,
  currentVersion: string,
): boolean {
  const text = (announcement ?? "").trim();
  if (!text) return false;
  const av = (announcementVersion ?? "").trim().replace(/^v/i, "");
  if (av && cmpVersion(currentVersion, av) >= 0) return false;
  const m = text.match(/v?(\d+\.\d+\.\d+)/i);
  if (m && cmpVersion(currentVersion, m[1]) >= 0) return false;
  return true;
}
