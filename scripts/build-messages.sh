#!/bin/bash
# Human-readable build output only. Keep menu prompts and machine-readable paths separate.
expanse_build_language() {
  local locale=${EXPANSE_BUILD_LANG:-}
  if [[ -z $locale && $OSTYPE == darwin* ]]; then
    # Terminal sessions can use C.UTF-8 even on a localized Mac.
    locale=$(/usr/bin/defaults read -g AppleLanguages 2>/dev/null |
      /usr/bin/sed -nE 's/^[[:space:]]*"?([a-zA-Z]+)([-_"].*|,?)$/\1/p' | head -n 1) || locale=''
  fi
  locale=${locale:-${LC_ALL:-${LC_MESSAGES:-${LANG:-en}}}}
  case ${locale%%[-_.@]*} in
    zh|ZH) echo zh ;;
    ja|JA) echo ja ;;
    de|DE) echo de ;;
    fr|FR) echo fr ;;
    es|ES) echo es ;;
    pt|PT) echo pt ;;
    *) echo en ;;
  esac
}
expanse_log_language=$(expanse_build_language)

expanse_build_log() {
  local -a labels
  # Bash 3.2 has no associative arrays. Use the same language order for every label.
  #              English Chinese Japanese German French Spanish Portuguese
  case $1 in
    ready) labels=('Toolchain ready' '构建环境已就绪' 'ビルド環境の準備完了' 'Build-Umgebung bereit' 'Environnement prêt' 'Entorno listo' 'Ambiente pronto') ;;
    build) labels=('Building' '正在构建' 'ビルド中' 'Build läuft' 'Compilation en cours' 'Compilando' 'Compilando') ;;
    app) labels=('App built' '应用构建完成' 'アプリのビルド完了' 'App erstellt' 'Application compilée' 'Aplicación compilada' 'Aplicativo compilado') ;;
    dmg) labels=('DMG created' 'DMG 制作完成' 'DMG 作成完了' 'DMG erstellt' 'DMG créé' 'DMG creado' 'DMG criado') ;;
    installer) labels=('Installer archived' '安装包已归档' 'インストーラーを保存しました' 'Installationspaket archiviert' 'Programme d’installation archivé' 'Instalador archivado' 'Instalador arquivado') ;;
    revision) labels=('Source revision' '源码版本' 'ソースのリビジョン' 'Quellcodeversion' 'Révision du code' 'Revisión del código' 'Revisão do código') ;;
    changes) labels=('Building with local changes' '构建包含本地修改' 'ローカルの変更を含めてビルド' 'Build mit lokalen Änderungen' 'Compilation avec modifications locales' 'Compilando con cambios locales' 'Compilando com alterações locais') ;;
    verified) labels=('Version verified' '版本验证通过' 'バージョン確認済み' 'Version geprüft' 'Version vérifiée' 'Versión verificada' 'Versão verificada') ;;
    signed) labels=('Signing identity verified' '签名身份验证通过' '署名 ID を確認しました' 'Signaturidentität geprüft' 'Identité de signature vérifiée' 'Identidad de firma verificada' 'Identidade de assinatura verificada') ;;
    unsigned) labels=('No distribution signature' '未使用发行签名' '配布用の署名なし' 'Keine Distributionssignatur' 'Sans signature de distribution' 'Sin firma de distribución' 'Sem assinatura de distribuição') ;;
    missing) labels=('Missing build tool' '缺少构建工具' 'ビルドツールがありません' 'Fehlendes Build-Werkzeug' 'Outil de compilation manquant' 'Falta una herramienta de compilación' 'Ferramenta de compilação ausente') ;;
    no_installer) labels=('No new installer found' '未找到新生成的安装包' '新しいインストーラーが見つかりません' 'Kein neues Installationspaket gefunden' 'Aucun nouvel installateur trouvé' 'No se encontró un instalador nuevo' 'Nenhum instalador novo encontrado') ;;
    failed) labels=('Build failed' '构建失败' 'ビルド失敗' 'Build fehlgeschlagen' 'Échec de la compilation' 'Error de compilación' 'Falha na compilação') ;;
    certificate) labels=('Signing certificate expires within 180 days' '签名证书将在 180 天内到期' '署名証明書の有効期限まで 180 日以内です' 'Signaturzertifikat läuft in 180 Tagen oder früher ab' 'Le certificat de signature expire dans les 180 jours' 'El certificado de firma caduca en 180 días o menos' 'O certificado de assinatura expira em até 180 dias') ;;
    error) labels=('Error' '错误' 'エラー' 'Fehler' 'Erreur' 'Error' 'Erro') ;;
    *) return 1 ;;
  esac
  local index
  case $expanse_log_language in
    zh) index=1 ;; ja) index=2 ;; de) index=3 ;; fr) index=4 ;; es) index=5 ;; pt) index=6 ;; *) index=0 ;;
  esac
  printf '%s: %s\n' "${labels[index]}" "$2"
}
