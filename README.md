# Barra isla dinámica

Reemplazo de la barra de tareas y el Inicio de Windows 11, escrito en Rust. Usa vidrio con Direct2D y DirectComposition.

## Qué hay

| Carpeta | Qué es |
|---|---|
| `globo/` | El programa (`globo.exe`). Abajo hay una píldora de vidrio con Inicio y el cajón ⇆. Arriba hay una isla con la flechita de iconos ocultos, la red, el volumen y el reloj. |
| `oficial/` | `vidrio.exe`: pone vidrio en los paneles nativos de Windows (Inicio, calendario y configuración rápida) e inyecta una DLL de XAML Diagnostics. No entra al Explorador, porque eso rompía Alt+Tab. |
| `boceto/boceto.html` | Boceto interactivo con todas las escenas y sus tiempos. Se abre en el navegador. |
| `inicio.html` | Primera recreación del Inicio, en HTML. |

## globo.exe

- **Cajón ⇆:** contiene todas las apps, ancladas y abiertas, y se abre solo con un clic. La barra crece desde su centro y no se mueve de su lugar.
- **Anclar arrastrando:** soltá programas, accesos directos o archivos sobre la barra desde el Explorador o el escritorio. El cajón se abre después de 250 ms y los iconos se corren para dejar lugar.
  - Si arrastrás algo que ya está anclado, solo cambia de lugar.
- **Reordenar:** arrastrá los iconos dentro del cajón.
- **Clic derecho en un icono:** anclar o desanclar, y cerrar ventanas.
- **Clic derecho en la barra o la isla:** configuración.
  - Lugar de la isla: arriba o abajo, a la izquierda, al centro o a la derecha.
  - Lugar de la barra: abajo a la izquierda, al centro o a la derecha.
  - Orden de Inicio y ⇆.
  - Hacia dónde abre el cajón. Si la barra está pegada a un borde, el borde decide.
  - Apariencia del vidrio, abrir al iniciar sesión y salir.
- **Animaciones:**
  - Al arrancar, la barra sube desde abajo y la isla baja desde arriba.
  - Los iconos del cajón tienen efecto lupa.
  - Al abrir una app, su icono rebota.
  - Inicio gira al pasar el ratón.
- **Isla escondida:** queda una rayita arriba que no le quita lugar a las ventanas. Se abre al pasar el ratón, con el escritorio al frente o cuando ninguna ventana tapa su lugar.
- **Programas abiertos siempre a la vista:** con el cajón cerrado, la barra muestra igual sus iconos. Al pasar el ratón por uno aparece la miniatura en vivo de sus ventanas, y con un clic la traés.
- **Alt+Tab propio, de vidrio:** tarjetas con la miniatura en vivo de cada ventana. Tab pasa a la siguiente ventana, Mayús+Tab vuelve, Esc cancela y soltar Alt la trae al frente.
- **Tamaño de la barra y de la isla:** en Apariencia y tamaño, de 40 % a 150 %, en vivo mientras se mueve el control.
- **Bandeja propia:** la flechita abre un panel de vidrio con los iconos de los programas (clic y clic derecho como en Windows). globo recibe los iconos con su propia ventana `Shell_TrayWnd` y le reenvía todo al Explorador, así que si se cierra nada se pierde.
- **Win+1…9:** abre, trae o minimiza el programa de ese lugar del cajón.
- **Animaciones:** la isla crece y se achica con un rebote; al cambiar de lugar, la barra y la isla se deslizan.
- **Vidrio en reposo:** si la pantalla no cambia por un rato, el vidrio baja a 4 refrescos por segundo.
- **Pantalla completa:** la barra y la isla se esconden en juegos y videos.
- **Tecla Windows:** abre este Inicio.
- **Salida:** al salir, o si el programa se cierra de golpe, un proceso guardián devuelve la barra de Windows.

### Compilar e instalar

```powershell
cargo build --release
.\target\release\globo.exe --install
```

`--install` copia el programa a `%LOCALAPPDATA%\Programs\Globo`, pone un acceso directo en la carpeta Inicio de Windows y lo abre. Con `--no-abrir` lo deja instalado sin abrirlo.

Otros modos:
- `--preview`: no oculta la barra de Windows.
- `--restore`: devuelve la barra de Windows.
- `--list`: muestra los ID de las apps para `pins.txt`.

Si la ruta del proyecto es muy larga, el enlazador de MSVC falla. En ese caso, definí `CARGO_TARGET_DIR` con una carpeta de ruta corta.

### Archivos junto al .exe

- `pins.txt`: lo anclado en la barra y en Inicio. La barra lo reescribe al anclar o desanclar.
- `ajustes.txt`: el vidrio, los tamaños, los lugares, el orden y el lado del cajón.
