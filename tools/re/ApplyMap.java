import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.symbol.SourceType;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.regex.*;

// Names a program from its MSVC linker map (first argument). Run it before auto-analysis, so that
// the demangler turns the names into classes and signatures. When the linker folded identical
// functions into one address, every name is added there and the first in the map is the primary.
public class ApplyMap extends GhidraScript {
    @Override
    public void run() throws Exception {
        Pattern line = Pattern.compile("^ [0-9a-f]{4}:[0-9a-f]{8}\\s+(\\S+)\\s+([0-9a-f]{8}) (f)?.*");
        int names = 0, functions = 0;
        for (String s : Files.readAllLines(Path.of(getScriptArgs()[0]), StandardCharsets.ISO_8859_1)) {
            Matcher m = line.matcher(s);
            if (!m.matches()) continue;
            Address a = toAddr(Long.parseLong(m.group(2), 16));
            if (!currentProgram.getMemory().contains(a)) continue;
            boolean first = currentProgram.getSymbolTable().getPrimarySymbol(a) == null;
            createLabel(a, m.group(1), first, SourceType.IMPORTED);
            names++;
            if (m.group(3) != null && getFunctionAt(a) == null) {
                disassemble(a);
                if (createFunction(a, null) != null) functions++;
            }
        }
        println("map names " + names + ", functions " + functions);
    }
}
