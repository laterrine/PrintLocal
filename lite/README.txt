PrintLocal Lite 0.7 : imprimer et numeriser en ligne de commande

Un seul executable, sans installation, sans Python, sans interface graphique.
Il parle a l'imprimante par IPP (impression, etat) et eSCL (numerisation) sur votre reseau local.
Utiliser uniquement sur un reseau de confiance : ces flux ne sont pas chiffres.

  printlocal etat 192.168.1.20
  printlocal imprimer 192.168.1.20 facture.pdf --papier a4 --qualite 4
  printlocal imprimer 192.168.1.20 photo.jpg --papier photo-10x15 --noir-blanc
  printlocal numeriser 192.168.1.20 scan.jpg --dpi 300
  printlocal aide

Vous designez l'imprimante par son adresse IPv4 privee ; rien n'est recherche ni envoye automatiquement.
Formats de document : PDF et JPEG. Taille maximale : 44 Mio. Ctrl+C annule proprement le travail en cours.
Une numerisation est ecrite dans un fichier .part puis renommee seulement si elle est complete.

Systemes : macOS 11+ (Apple silicon) et 10.13+ (Intel) ; Windows 10 et suivants, 64 ou 32 bits ;
Linux 64 bits, 32 bits (i686) et ARMv7 (ex. Raspberry Pi 2 et suivants), binaire statique.
Les versions les plus anciennes annoncees (macOS 10.13, ARMv7, Windows 32 bits) n'ont pas encore ete essayees sur machine reelle.
Windows 7 et 8 ne sont pas pris en charge (bibliotheque standard Rust). Voir docs/lite.md.

Licences des composants inclus : LICENSE.txt (PrintLocal, MIT), roxmltree.txt, Rust.txt (et Zig.txt hors macOS).
