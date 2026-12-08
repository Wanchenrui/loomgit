import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import javax.tools.*;

// Compile the upstream source JAR directly. No source extraction or host Gson installation is required.
final class CompileGson {
    public static void main(String[] args) throws Exception {
        JavaCompiler compiler = ToolProvider.getSystemJavaCompiler();
        try (StandardJavaFileManager manager = compiler.getStandardFileManager(null, Locale.ROOT, StandardCharsets.UTF_8)) {
            manager.setLocationFromPaths(StandardLocation.SOURCE_PATH, List.of(Path.of(args[0])));
            manager.setLocationFromPaths(StandardLocation.CLASS_OUTPUT, List.of(Files.createDirectories(Path.of(args[1]))));
            Iterable<JavaFileObject> sources = manager.list(StandardLocation.SOURCE_PATH, "com.google.gson",
                Set.of(JavaFileObject.Kind.SOURCE), true);
            List<String> options = List.of("--release", "11", "-proc:none", "-encoding", "UTF-8");
            if (!compiler.getTask(null, manager, null, options, null, sources).call())
                throw new IllegalStateException("Could not compile bundled Gson for Java 11");
        }
    }
}
