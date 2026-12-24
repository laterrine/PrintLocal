#!/bin/zsh -f
cd "${0:A:h}" || exit 1
print 'PrintLocal — Diagnostic HP en lecture seule'
print '1. Connecte ce Mac au Wi-Fi Direct de la DeskJet 2630.'
print '2. Reste connecté même si macOS indique « Pas d’Internet ».'
print '3. Une fois connecté, appuie sur Entrée pour tester 192.168.223.1.'
print 'Pour annuler, tape q puis Entrée.'
read -r choix || exit 1
[[ -z "$choix" ]] || exit 0
print 'Diagnostic en cours…'
if /opt/homebrew/bin/python3 -IB tools/diagnostic.py; then
  print 'Rapport enregistré dans PrintLocal/reports. Tu peux reprendre ton Wi-Fi habituel.'
else
  print 'Échec du diagnostic. Reprends ton Wi-Fi habituel et signale l’erreur.'
fi
read -r '?Appuie sur Entrée pour terminer.'
