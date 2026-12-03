"""Reinsert edited export PNGs into a new ISO, with fixed resource extents."""
from collections import defaultdict
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import struct
import tempfile
import zlib

from romkit_core.analysis.containers import _children, recognized_container, Traversal
from romkit_core.errors import ValidationError
from romkit_core.image.pixels import png_rgba
from romkit_core.platforms.iso9660 import Iso9660Reader
from romkit_core.tasks import report


@dataclass(frozen=True)
class ImageBuildResult:
    path: Path
    images: int
    resources: int


def _digest(path, progress=None):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while block := stream.read(1024 * 1024):
            report(progress, stream.tell(), path.stat().st_size, "Comprobando imagen original")
            digest.update(block)
    return digest.hexdigest()


def _safe_file(root, relative):
    relative = Path(relative)
    if relative.is_absolute() or any(p in ('..', '') for p in relative.parts):
        raise ValidationError('Ruta de imagen fuera del proyecto')
    path = root / relative
    if not path.resolve().is_relative_to(root) or any(p.is_symlink() for p in (path,*path.parents)):
        raise ValidationError('No se admiten enlaces ni rutas fuera del proyecto de imágenes')
    if not path.is_file() or path.stat().st_size > 64*1024*1024:
        raise ValidationError('Falta una imagen exportada o supera el límite de 64 MiB')
    return path


def _compress(data, capacity, gzip=False):
    choices=[]
    for strategy in (zlib.Z_DEFAULT_STRATEGY,zlib.Z_FILTERED,zlib.Z_RLE,zlib.Z_HUFFMAN_ONLY,zlib.Z_FIXED):
        encoder=zlib.compressobj(9,zlib.DEFLATED,31 if gzip else 15,9,strategy)
        choices.append(encoder.compress(data)+encoder.flush())
    stored=min(choices,key=len)
    if len(stored)>capacity:
        raise ValidationError(f'Recurso comprimido: necesita {len(stored)} bytes y dispone de {capacity}; ampliación no implementada')
    return stored


def rewrite_payload(data, logical, leaf, edit, depth=0):
    if depth>8:
        raise ValidationError('Demasiados contenedores anidados')
    if logical==leaf:
        if recognized_container(data):
            raise ValidationError('Contenedor sin índice compatible: no puede reinsertarse mediante escaneo')
        return edit(data)
    children=list(_children(data,logical,Traversal()))
    chosen=[(i,name,raw) for i,(name,raw) in enumerate(children) if leaf==name or leaf.startswith(name+'!')]
    if len(chosen)!=1:
        raise ValidationError('La procedencia de la imagen no coincide con un contenedor compatible')
    i,name,raw=chosen[0]
    replacement=rewrite_payload(raw,name,leaf,edit,depth+1)
    if len(replacement)!=len(raw):
        raise ValidationError('No se admite crecimiento de imágenes dentro del contenedor')
    if data.startswith(b'BND\0'):
        _,at,length,_=struct.unpack_from('<4I',data,32+i*16)
        ranges=[struct.unpack_from('<2I',data,32+n*16+4) for n in range(len(children))]
        if any(n!=i and at<other+size and other<at+length for n,(other,size) in enumerate(ranges)):
            raise ValidationError('Entradas BND solapadas')
        output=bytearray(data);output[at:at+length]=replacement
        return bytes(output)
    if name==logical+'!decompressed':
        stored=_compress(replacement,len(data),data.startswith(b'\x1f\x8b'))
        return stored.ljust(len(data),b'\0')
    raise ValidationError('Escritura del contenedor no implementada (ZIP u otra variante)')


def _edit_resource(raw, root_name, edits):
    output = raw
    for entry, png in edits:
        def edit(payload):
            at, length = entry['offset'], entry['length_bytes']
            if not isinstance(at, int) or not isinstance(length, int) or at < 0 or length <= 0 or at + length > len(payload):
                raise ValidationError('Límites de imagen incorrectos')
            old = payload[at:at + length]
            if hashlib.sha256(old).hexdigest() != entry['sha256']:
                raise ValidationError('Hash del PNG original incorrecto')
            width, height, _ = png_rgba(old)
            if png_rgba(png)[:2] != (width, height) or len(png) > length:
                raise ValidationError(f'PNG: conserva {width}x{height}; necesita {len(png)} bytes y dispone de {length}')
            result = bytearray(payload)
            result[at:at + length] = png.ljust(length, b'\0')
            return bytes(result)
        output = rewrite_payload(output, root_name, entry['source'], edit)
    return output


def rebuild_images(project, workspace, image, destination, *, progress=None):
    project=Path(project).resolve(strict=True);destination=Path(destination).absolute()
    if destination.exists() or destination.is_symlink() or destination.resolve()==image.path.resolve():
        raise ValidationError('Elige un nombre nuevo para la ISO con imágenes')
    manifest_path=_safe_file(project,'imagenes.json')
    manifest=json.loads(manifest_path.read_text(encoding='utf-8'))
    if manifest.get('schema_version')!=2:
        raise ValidationError('Exportación antigua: vuelve a buscar y extraer imágenes para crear metadata de reinserción')
    if (image.selected_platform!='psp' or manifest.get('source_sha256')!=image.sha256
            or workspace.load_source_metadata().sha256!=image.sha256 or _digest(image.path,progress)!=image.sha256):
        raise ValidationError('Las imágenes no corresponden a la ROM PSP original abierta')
    entries=manifest.get('images',[])
    if not isinstance(entries,list) or len(entries)>100000:
        raise ValidationError('Manifiesto de imágenes demasiado grande o inválido')
    groups=defaultdict(list);cache={};origins={};count=0;modified_bytes=0;claims={};targets={}
    for entry in entries:
        path=_safe_file(project,entry['file'])
        if path not in cache:
            content=path.read_bytes();digest=hashlib.sha256(content).hexdigest()
            cache[path]=(digest,content if digest!=entry['sha256'] else None)
            if digest!=entry['sha256']:
                modified_bytes+=len(content)
                if modified_bytes>256*1024*1024:
                    raise ValidationError('Límite de 256 MiB de imágenes modificadas por importación; divide el trabajo en lotes')
        digest,png=cache[path]
        if digest==entry['sha256']:
            continue
        if png is None:raise ValidationError('Hash original contradictorio para un PNG deduplicado')
        png_rgba(png)
        origin=entry.get('origin')
        if not isinstance(origin, dict) or origin.get('adapter') != 'file':
            raise ValidationError('La edición base solo admite imágenes de archivos extraídos')
        if entry['source_format'] != 'png':
            raise ValidationError('La edición base solo permite sustituir imágenes PNG')
        claim = origin.get('logical_path')
        if not isinstance(claim, str) or not claim:
            raise ValidationError('Falta el recurso original en el manifiesto')
        key = json.dumps(origin, sort_keys=True)
        if claim in claims and claims[claim]!=key:
            raise ValidationError('Procedencias contradictorias para el mismo recurso')
        claims[claim]=key
        target=(key,entry['source'],entry['offset'],entry['surface'])
        if target in targets:
            if targets[target]!=digest:raise ValidationError('Dos PNG distintos intentan sustituir la misma imagen')
            continue
        targets[target]=digest
        origins[key]=origin;groups[key].append((entry,png));count+=1
    reader=Iso9660Reader()
    with tempfile.TemporaryDirectory(prefix='romkit-images-build-') as temporary:
        staging=Path(temporary);replacements={}
        with reader.open(image.path) as iso:
            iso_entries={e.logical_path:e for e in reader.walk(iso) if not e.is_directory}
            def extract(logical):
                if logical not in iso_entries:
                    raise ValidationError('Falta el recurso original en la ISO')
                path=reader.destination_path(staging,iso_entries[logical])
                if not path.exists():reader.extract_file(iso,iso_entries[logical],staging)
                return path
            for n,(key,edits) in enumerate(groups.items()):
                origin = origins[key]
                report(progress,n,len(groups),'Reconstruyendo imágenes')
                logical = origin['logical_path']
                path = extract(logical)
                raw = path.read_bytes()
                if hashlib.sha256(raw).hexdigest() != origin['sha256']:
                    raise ValidationError('Hash del recurso original incorrecto')
                output = _edit_resource(raw, logical, edits)
                if len(output) != len(raw):
                    raise ValidationError('El tamaño del recurso ha cambiado')
                path.write_bytes(output)
                replacements[logical] = path
        reader.patch_copy(image.path,destination,replacements,progress=progress,expected_sha256=image.sha256)
    return ImageBuildResult(destination,count,len(groups))
