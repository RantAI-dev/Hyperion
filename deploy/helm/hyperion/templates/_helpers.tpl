{{/*
Common names and labels. Keep the selectors stable: changing them orphans pods.
*/}}

{{- define "hyperion.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "hyperion.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "hyperion.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "hyperion.labels" -}}
helm.sh/chart: {{ include "hyperion.chart" . }}
{{ include "hyperion.selectorLabels" . }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end -}}

{{- define "hyperion.selectorLabels" -}}
app.kubernetes.io/name: {{ include "hyperion.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{- define "hyperion.apiSelectorLabels" -}}
{{ include "hyperion.selectorLabels" . }}
app.kubernetes.io/component: api
{{- end -}}

{{- define "hyperion.workerSelectorLabels" -}}
{{ include "hyperion.selectorLabels" . }}
app.kubernetes.io/component: worker
{{- end -}}

{{- define "hyperion.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{- default (include "hyperion.fullname" .) .Values.serviceAccount.name -}}
{{- else -}}
{{- default "default" .Values.serviceAccount.name -}}
{{- end -}}
{{- end -}}

{{- define "hyperion.image" -}}
{{- printf "%s:%s" .Values.image.repository (default .Chart.AppVersion .Values.image.tag) -}}
{{- end -}}

{{- define "hyperion.databaseSecretName" -}}
{{- if .Values.database.existingSecret -}}
{{- .Values.database.existingSecret -}}
{{- else -}}
{{- printf "%s-database" (include "hyperion.fullname" .) -}}
{{- end -}}
{{- end -}}

{{- define "hyperion.encryptionSecretName" -}}
{{- if .Values.encryption.existingSecret -}}
{{- .Values.encryption.existingSecret -}}
{{- else -}}
{{- printf "%s-encryption" (include "hyperion.fullname" .) -}}
{{- end -}}
{{- end -}}

{{- define "hyperion.databaseUrl" -}}
{{- if .Values.database.bundled.enabled -}}
{{- printf "postgres://%s:%s@%s-postgres:5432/%s" .Values.database.bundled.user (urlquery .Values.database.bundled.password) (include "hyperion.fullname" .) .Values.database.bundled.database -}}
{{- else -}}
{{- required "set database.url, database.existingSecret, or database.bundled.enabled" .Values.database.url -}}
{{- end -}}
{{- end -}}

{{- define "hyperion.postgresSecretName" -}}
{{- printf "%s-postgres" (include "hyperion.fullname" .) -}}
{{- end -}}

{{- define "hyperion.migrateHook" -}}
{{- if and .Values.database.existingSecret .Values.encryption.existingSecret -}}
pre-install,pre-upgrade
{{- else -}}
post-install,pre-upgrade
{{- end -}}
{{- end -}}
