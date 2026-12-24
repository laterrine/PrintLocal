from pathlib import Path
import re
root=Path("desktop")
icons=root/"icons"
html=(root/"index.html").read_text()
for ext in ("css","html","js"):
    html=html.replace("@workspace"+ext.upper(),(root/("workspace."+ext)).read_text())
def icon(match):
    svg=(icons/(match[1]+".svg")).read_text()
    svg=svg[svg.index("<svg"):]
    if 'class="lucide' not in svg:
        # Icônes pleines : même taille que Lucide, noir suivant le thème, pas d'infobulle, pixels nets.
        svg=re.sub(r"<title>.*?</title>\s*","",svg,flags=re.S)
        svg=svg.replace('fill="#000000"','fill="currentColor"')
        svg=svg.replace("<svg",'<svg class="lucide" shape-rendering="crispEdges"',1)
    return svg.replace("<svg",'<svg aria-hidden="true"',1)
html=re.sub(r"@icon\(([\w-]+)\)",icon,html)
html=html.replace("@printer",(root/"printer.svg").read_text())
Path("dist/PrintLocal.app/Contents/Resources/index.html").write_text(html)
