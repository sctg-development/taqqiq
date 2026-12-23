# 10. Kubernetes

`charts/taqqiq-explorer` deploys a **disposable** explorer: nothing is stored on a
persistent volume, and deleting the release leaves nothing behind.

## What happens at each start

| Container | Role | Receives |
|---|---|---|
| `load-database` | downloads the encrypted database, checks its checksum, decrypts it | the database key |
| `load-model` | downloads the language model from Hugging Face (optional) | nothing |
| `create-users` | creates the accounts | the passwords |
| `explorer` | the server | neither the key nor the passwords |

The files live in an `emptyDir` in memory, never written to the disk of the node. The pod
needs outgoing HTTPS to `raw.githubusercontent.com` and `huggingface.co`.

There is one pod only, because each one signs sessions with its own key. A restart signs
everybody out, and accounts always come back as they are in the Secret.

The image `sctg/taqqiq-explorer` exists for amd64 and arm64. By default the chart uses the
image **and the encrypted database of its own version**: pin the chart and all is pinned.

## With Argo CD and SOPS

```yaml
apiVersion: argoproj.io/v1alpha1
kind: Application
metadata:
  name: taqqiq
  namespace: argocd
spec:
  project: default
  destination: { server: https://kubernetes.default.svc, namespace: taqqiq }
  source:
    repoURL: https://github.com/sctg-development/taqqiq.git
    targetRevision: v0.1.0
    path: charts/taqqiq-explorer
    helm:
      valuesObject:
        usersSecret: taqqiq
        database: { keySecret: taqqiq }
        ingress:
          enabled: true
          hostname: taqqiq.example.org
          ingressClassName: nginx
          tls: { certIssuer: letsencrypt }
  syncPolicy:
    syncOptions: [CreateNamespace=true]
```

The Secret, encrypted with SOPS, is applied by whatever decrypts yours (KSOPS,
sops-secrets-operator...). One Secret can hold both:

```yaml
apiVersion: v1
kind: Secret
metadata: { name: taqqiq, namespace: taqqiq }
stringData:
  key: the key given to encrypt-database.sh
  users.json: |
    [
      {"user": "alice", "password": "a long password", "role": "admin"},
      {"user": "bob", "password": "another password", "role": "reader"}
    ]
```

`sops encrypt --encrypted-regex '^(data|stringData)$' -i secret.yaml` encrypts the values
and leaves the names readable. The chart cannot see changes in such a Secret: restart the
pod after changing it.

If SOPS decrypts Helm **values** instead (helm-secrets), put `users` and `database.key` in
that values file. The chart creates the Secret and restarts the pod on changes.

## Cloudflare tunnel

`cloudflared.enabled: true` adds the `cloudflared` chart: a second pod opens the tunnel from
the inside, so that no port nor address of the cluster is exposed. Leave `ingress` off.

1. Create the tunnel and its DNS name, on any computer:

   ```sh
   cloudflared tunnel login
   cloudflared tunnel create taqqiq-tunnel          # writes ~/.cloudflared/<UUID>.json
   cloudflared tunnel route dns taqqiq-tunnel taqqiq.example.org
   ```

2. The credentials of that chart can only be given as values. With Argo CD and helm-secrets,
   wrap the chart in one of your own repository, with the version in `Chart.yaml`:

   ```yaml
   dependencies:
     - name: taqqiq-explorer
       version: 0.1.0
       repository: https://charts.example.org/    # any repository holding the package
   ```

   `values.yaml`:

   ```yaml
   taqqiq-explorer:
     cloudflared:
       enabled: true
       TunnelID: taqqiq-tunnel
       config: |
         tunnel: taqqiq-tunnel
         credentials-file: /etc/cloudflared/creds/credentials.json
         metrics: 0.0.0.0:2000
         no-autoupdate: true
         ingress:
           - hostname: taqqiq.example.org
             service: https://taqqiq-explorer:443
             originRequest: { noTLSVerify: true }
           - service: http_status:404
   ```

   `secrets.sops.yaml`, encrypted, listed as `secrets://secrets.sops.yaml` in `valueFiles`:

   ```yaml
   taqqiq-explorer:
     users:
       - { user: alice, password: "a long password", role: admin }
     database: { key: the key given to encrypt-database.sh }
     cloudflared:
       credentials: { AccountTag: "...", TunnelSecret: "...", TunnelID: "..." }
   ```

3. Name the Argo CD application `taqqiq-explorer`: `https://taqqiq-explorer:443` is made from
   the release name. The chart refuses a configuration that does not match.

Good to know:

- `noTLSVerify` is needed because the certificate of the pod is self-signed. The server only
  speaks HTTPS: `http://` would give "Bad gateway".
- **Leave `cert` out** (`cert.pem`). A tunnel with a credentials file runs without it, that
  chart would store it readable in a ConfigMap, and it can manage all tunnels of the account.
- `cloudflared` does not see changes of its configuration:
  `kubectl rollout restart deploy/cloudflared`.
- One tunnel per namespace: the name of the deployment, `cloudflared`, is fixed.
- The address is public, and only the passwords of this application protect the data.
  Cloudflare Access, or oauth2-proxy between the tunnel and the service, adds a
  second barrier. With oauth2-proxy, disable this tunnel and use one of your wrapper, as the
  check above expects a direct link.

## Ingress

The server only speaks HTTPS, so the ingress must reach it over HTTPS. The default
annotation does this for ingress-nginx; other controllers need theirs in
`ingress.annotations` or `service.annotations`. Without an ingress:
`kubectl port-forward svc/<name> 8443:443`.

## Updating the encrypted database

After a new `import` or `index`, with the server stopped: `scripts/encrypt-database.sh`,
then commit the encrypted file together with `values.yaml`, and publish a version. Each
one adds 15 MB to the Git history for ever.

The script takes `DATABASE_KEY` from `.env`. It must differ from `CRYPTOKEN`, the key of the
full backup: the cluster then holds a key that opens nothing but this database.
