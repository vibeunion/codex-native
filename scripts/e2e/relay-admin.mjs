// Loopback REST client for local cnx-relayd health, license issuance, and renewal tests.

export async function fetchRelayHealth(baseUrl) {
  const res = await fetch(`${baseUrl}/v1/health`);
  if (!res.ok) return null;
  return res.json();
}

export async function issueRelayLicense(baseUrl, adminSecret, body) {
  const res = await fetch(`${baseUrl}/admin/v1/licenses/issue`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${adminSecret}`,
    },
    body: JSON.stringify(body),
  });
  return { status: res.status, data: await res.json() };
}

export async function renewRelayLicense(baseUrl, adminSecret, body) {
  const res = await fetch(`${baseUrl}/admin/v1/licenses/renew`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${adminSecret}`,
    },
    body: JSON.stringify(body),
  });
  return { status: res.status, data: await res.json() };
}
