# Mission Center Randy Lite · 0.7.0

> [!IMPORTANT]
> Esta versión ya no recibe mantenimiento. Las correcciones y mejoras se publican en **[Mission Center Zero](https://github.com/Maxdesigna7x/Mission-Center-Zero)**. Si vas a instalar la aplicación, usa esa versión.

Prototipo independiente para Linux x86-64. La interfaz usa Rust, GTK4 y Cairo. La ventana tiene fondo #181818 y controles propios. No necesita Libadwaita ni inicia Magpie. Si existe una selección explícita de GSK_RENDERER, la respeta.

![Mission Center Randy Lite con las gráficas de CPU y el panel de dispositivos](capturas/rendimiento.png)

## Instalación

Necesitas Rust, Cargo, pkg-config, las bibliotecas de desarrollo de GTK4 y un compilador de C.

```bash
git clone https://github.com/Maxdesigna7x/Mission-Center-Randy-Lite.git
cd Mission-Center-Randy-Lite
./install.sh
```

El instalador compila la aplicación y la instala para tu usuario en `~/.local/bin/mission-center-randy-lite`. También crea el acceso en el menú de aplicaciones.

## Uso

- Ctrl+1, Ctrl+2 y Ctrl+3 cambian entre Rendimiento, Aplicaciones y Servicios.
- Elige un dispositivo en la columna izquierda. Pulsa el lápiz para mostrar los interruptores. Arrastra las filas desde los seis puntos para ordenar. El orden se guarda al soltar. Pulsa la marca de verificación para guardar la visibilidad en el directorio de configuración de Lite. Al menos un dispositivo permanece visible.
- Espacio pausa o reanuda las lecturas fuera del buscador. Al cambiar de pestaña se reanuda la actualización. Esc cierra el buscador o la ventana.
- Ctrl+F lleva al buscador de procesos o servicios. Pulsa el encabezado de una columna para ordenar y repite para invertir el orden.

## Alcance

Usa /proc y /sys. Con varias GPU, se consulta el dispositivo principal de Wayland cada cinco segundos. Si no está disponible, se prioriza una salida activa y después la GPU de arranque. Al cambiar de dispositivo, se limpia su historial.

- NVIDIA usa NVML por dirección PCI o nvidia-smi. Las Radeon con AMDGPU leen los sensores de Linux. La VRAM se dibuja desde cero hasta la capacidad total detectada.
- Para las integradas Intel y las APU Ryzen identificadas por AMDGPU, se indica memoria compartida y se grafica la frecuencia. En Intel, la carga puede ser una estimación del motor de renderizado de los clientes accesibles. El detalle por proceso requiere NVIDIA.
- Los sensores y la identificación de las APU dependen del controlador y los permisos del nodo de renderizado. Las lecturas ausentes se muestran con un guion.

Si Resource Sidebar está activa y su historial es reciente, se cargan hasta 60 muestras de CPU, memoria y GPU. El resto de las gráficas se llena mientras la ventana está abierta. El menú ⋮ permite elegir 0,25, 0,5, 1, 2 o 5 segundos y activar o desactivar el suavizado. Se guardan ambos ajustes. Por defecto se actualiza cada medio segundo con suavizado. Las gráficas conservan una ventana de 60 segundos. Para desplazar la curva entre mediciones se muestra con un intervalo de retraso. Las cifras muestran la última lectura. Las temperaturas de disco se leen cada 4 segundos. Cuando falta una lectura de hwmon, se consulta SMART mediante UDisks como máximo cada 30 segundos.

La memoria usa datos de udev. El Wi-Fi consulta nmcli sin escanear y la dirección se obtiene con ip. La telemetría ampliada de GPU y la VRAM por PID requieren NVML compatible.

## Aplicaciones

La fila Total está fija debajo de los encabezados. Suma los valores disponibles de cada PID una sola vez, incluso al filtrar o contraer grupos. No incluye duplicados de las filas de aplicaciones ni de las ventanas web. Los valores pueden diferir de las lecturas globales de Rendimiento por los permisos de lectura, la memoria del núcleo o el solapamiento de tareas de GPU.

Los programas se agrupan según el lanzador de la sesión GNOME. Los procesos sin un grupo reconocido aparecen por separado. Las ventanas web instaladas se identifican por los eventos de apertura y cierre en el archivo Apps_ activo de Chrome. El consumo permanece en el navegador para evitar duplicados.

La memoria de cada proceso se mide con PSS. Tras la lectura inicial se revisa por turnos cada ocho ciclos si el RSS cambió al menos 64 páginas desde la última lectura. Se vuelve a medir cada 64 ciclos aunque el RSS no cambie, porque puede variar la memoria compartida. Si Linux no permite consultar PSS se usa RSS. La columna de red consulta ss de iproute2 como máximo una vez por segundo y compara contadores de conexiones TCP establecidas que sigan abiertas entre muestras. Puede incluir conexiones locales y omitir las muy breves. Las columnas GPU y VRAM por PID requieren compatibilidad con NVML. Los porcentajes de actividad de la GPU pueden solaparse. Un guion indica que no hay lectura.

El clic normal selecciona una fila. Solo la flecha a la izquierda despliega los procesos de una aplicación. El clic derecho abre las opciones para terminar, forzar el cierre, enviar señales o ver propiedades. Las acciones sobre procesos requieren confirmación.

La cuadrícula alterna el mapa de calor y la flecha expande o contrae los programas. Selecciona una aplicación o un PID para ver detalles, terminar o forzar el cierre. El cierre de una aplicación afecta a sus procesos propios y requiere confirmación. Al buscar solo se permite actuar sobre un PID individual. Las ventanas web compartidas carecen de acciones de cierre.

## Servicios

Usa el menú de clic derecho para iniciar, detener o reiniciar una unidad. Selecciona una unidad o haz doble clic para ver sus detalles. Los botones de inicio, reinicio y parada piden confirmación. systemd aplica los permisos de tu sesión y puede solicitar autenticación para unidades del sistema. Los estados se consultan con systemctl mientras la pestaña está abierta.

La ventana se abre a 1200 × 900 píxeles lógicos si la pantalla lo permite.

## Pruebas

```sh
cargo build --release --locked
cargo test --release --locked
./target/release/mission-center-randy-lite --check
./target/release/mission-center-randy-lite --bench
cargo test --release --locked run_all_benchmarks -- --ignored --nocapture
./tools/bench.sh --rounds 7 --idle-secs 5 --csv bench_lite.csv
```

El script `./tools/bench.sh` automatiza los micro-benchmarks de muestreo/procesos/Cairo, mide el arranque en múltiples rondas (min, mediana, promedio y p95) y evalúa el consumo propio en reposo (`%CPU`, `RSS` y `PSS`).

El modo --check requiere una sesión gráfica y servicios de systemd. Prueba las pestañas, búsquedas, selección de dispositivos y pausa. El modo --bench imprime el tiempo entre la entrada en main y la señal after-paint del primer cuadro. La detección detallada de la GPU comienza después de ese cuadro.

La prueba run_all_benchmarks mide el muestreo, los procesos y el dibujo. Las ocho iteraciones consecutivas de procesos reutilizan la última consulta TCP si ha transcurrido menos de un segundo. El promedio de actualización normal excluye el primer ciclo de red y temperatura de disco.

La comparación incluida usa siete rondas alternadas en la misma pantalla virtual de Mutter y Wayland. Los tiempos dependen de la carga del sistema. El archivo comparacion.csv tiene una fila por ronda, en milisegundos.

El código reutiliza funciones de Randy Monitor y mantiene configuraciones y archivos propios. Licencia GPL-3.0-or-later.

La prueba opcional de integración de systemd usa una unidad temporal propia con sleep y requiere una sesión de usuario systemd. Se ejecuta con `cargo test --release --locked transient_unit -- --ignored`.

## Apariencia

El icono SVG procede de Task Manager (io.github.stephenlovino.TaskManager, GPL-3.0-or-later). Lite conserva su propio identificador. Los colores predeterminados son CPU #338AE8, memoria #64D0FF, discos #8AE43D, red #FF4848 y GPU #DF5FFF. Las lecturas numéricas son blancas.

En Rendimiento, pulsa el lápiz y el cuadrado de color de cualquier dispositivo. Arrastra en el plano para ajustar saturación y brillo, mueve el tono en el arcoíris o escribe seis cifras hexadecimales. El cuadrado grande muestra el color elegido. Los pequeños recuperan el predeterminado y el color anterior si es distinto. Al cerrar el selector se guarda el último valor válido por identificador de dispositivo en el archivo colors.json de la configuración de Lite.

Las líneas usan el color elegido. Los rellenos, bordes y mapas de calor usan transparencias. Cuando varios discos o interfaces tienen colores distintos, el mapa de calor agregado conserva el color predeterminado de la categoría.
