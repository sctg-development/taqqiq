{{/*
Shared names. The release name is used alone when it already contains the name of the
chart, which avoids "taqqiq-explorer-taqqiq-explorer".
*/}}
{{- define "taqqiq.name" -}}
{{- if contains .Chart.Name .Release.Name -}}
{{ .Release.Name | trunc 50 | trimSuffix "-" }}
{{- else -}}
{{ printf "%s-%s" .Release.Name .Chart.Name | trunc 50 | trimSuffix "-" }}
{{- end -}}
{{- end }}

{{/* Labels that identify the pods. They can never change on an existing release. */}}
{{- define "taqqiq.selector" -}}
app.kubernetes.io/name: {{ .Chart.Name }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/* All labels. */}}
{{- define "taqqiq.labels" -}}
{{ include "taqqiq.selector" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ .Chart.Name }}-{{ .Chart.Version }}
{{- end }}

{{/*
Accounts as JSON. Errors give the position of an account, never its content, as they are
shown by Argo CD. An unquoted password such as 12345678 is a number for YAML, and would
be silently altered.
*/}}
{{- define "taqqiq.users" -}}
{{- if not .Values.users }}{{ fail "define at least one account in `users`, or name a Secret in `usersSecret`" }}{{ end }}
{{- $list := list }}
{{- range $i, $u := .Values.users }}
{{- if not (and (kindIs "string" $u.user) (kindIs "string" $u.password)) }}
{{- fail (printf "users[%d]: user and password must be quoted texts" $i) }}
{{- end }}
{{- if not (has $u.role (list "reader" "admin")) }}{{ fail (printf "users[%d]: the role must be reader or admin" $i) }}{{ end }}
{{- $list = append $list (dict "user" $u.user "password" $u.password "role" $u.role) }}
{{- end }}
{{- toJson $list }}
{{- end }}

{{/*
Refuses a tunnel that cannot work. The configuration is a plain text for the cloudflared
chart, which does not check it: the mistake would only show as a "Bad gateway" page.
*/}}
{{- define "taqqiq.checkTunnel" -}}
{{- with .Values.cloudflared }}
{{- if .enabled }}
{{- $origin := printf "https://%s:%v" (include "taqqiq.name" $) $.Values.service.port }}
{{- if not (contains (printf "service: %s\n" $origin) .config) }}{{ fail (printf "cloudflared.config must contain `service: %s`" $origin) }}{{ end }}
{{- range $key := list "AccountTag" "TunnelSecret" "TunnelID" }}
{{- if not (get $.Values.cloudflared.credentials $key | default "" | regexMatch "^[^ ]{8,}$") }}{{ fail (printf "cloudflared.credentials.%s is required" $key) }}{{ end }}
{{- end }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Settings common to all containers. They all use the same image: only one download, and
versions that cannot differ. Nothing in it needs to write outside the mounted volumes.
*/}}
{{- define "taqqiq.container" -}}
image: {{ .Values.image.repository }}:{{ .Values.image.tag | default .Chart.AppVersion }}
imagePullPolicy: {{ .Values.image.pullPolicy }}
resources:
  {{- toYaml .Values.resources | nindent 2 }}
securityContext:
  allowPrivilegeEscalation: false
  readOnlyRootFilesystem: true
  capabilities:
    drop: [ALL]
{{- end }}
