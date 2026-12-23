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
